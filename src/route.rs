use crate::magic_packet::send_magic_packet;
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};

use std::process;

use axum::{
    extract::State,
    http::{header, HeaderMap, HeaderValue, Request, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use tokio::net::TcpListener;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::Level;

#[derive(Serialize)]
struct EchoResponse {
    message: String,
    magic_packet_sent: bool,
    mac_address: String,
    error: Option<String>,
}

#[derive(Deserialize)]
struct LoginRequest {
    username: String,
    password: String,
    #[serde(default)]
    remember: bool,
}

#[derive(Clone)]
struct Credentials {
    username: String,
    password: String,
}

#[derive(Clone)]
struct AppState {
    mac_address: String,
    credentials: Option<Credentials>,
    session_token: String,
}

fn extract_client_ip(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(',').next().unwrap_or(value).trim().to_string())
        .or_else(|| {
            headers
                .get("x-real-ip")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "unknown".to_string())
}

pub async fn route(
    listener: TcpListener,
    mac_address: String,
    username: Option<String>,
    password: Option<String>,
) -> () {
    let credentials = match (username, password) {
        (Some(username), Some(password)) => Some(Credentials { username, password }),
        _ => None,
    };
    let session_token = create_session_token();
    let state = AppState {
        mac_address,
        credentials,
        session_token,
    };

    let app = Router::new()
        .route("/wake", post(post_wake))
        .route("/login", post(post_login))
        .route("/", get(get_index))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(|request: &Request<_>| {
                    let client_ip = extract_client_ip(request.headers());

                    tracing::info_span!(
                        "request",
                        method = %request.method(),
                        uri = %request.uri(),
                        version = ?request.version(),
                        client_ip = %client_ip,
                    )
                })
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .with_state(state);

    println!("Server started");

    axum::serve(listener, app).await.unwrap_or_else(|e| {
        eprintln!("Failed to start server: {}", e);
        process::exit(1);
    })
}
async fn get_index(State(state): State<AppState>, headers: HeaderMap) -> Html<&'static str> {
    if state.credentials.is_none() || has_valid_session(&headers, &state) {
        Html(include_str!("../public/wake.html"))
    } else {
        Html(include_str!("../public/index.html"))
    }
}

async fn post_login(State(state): State<AppState>, Json(request): Json<LoginRequest>) -> Response {
    let Some(credentials) = &state.credentials else {
        return StatusCode::NOT_FOUND.into_response();
    };

    if request.username != credentials.username || request.password != credentials.password {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let cookie = if request.remember {
        format!(
            "wake_session={}; Path=/; HttpOnly; SameSite=Strict; Max-Age=28800",
            state.session_token
        )
    } else {
        format!(
            "wake_session={}; Path=/; HttpOnly; SameSite=Strict",
            state.session_token
        )
    };
    let Ok(cookie_value) = HeaderValue::from_str(&cookie) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };

    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .insert(header::SET_COOKIE, cookie_value);
    response
}

async fn post_wake(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, Json<EchoResponse>) {
    if state.credentials.is_some() && !has_valid_session(&headers, &state) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(EchoResponse {
                message: body,
                magic_packet_sent: false,
                mac_address: String::new(),
                error: Some("Login required".to_string()),
            }),
        );
    }

    match send_magic_packet(&state.mac_address) {
        Ok(()) => (
            StatusCode::OK,
            Json(EchoResponse {
                message: body,
                magic_packet_sent: true,
                mac_address: state.mac_address.clone(),
                error: None,
            }),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(EchoResponse {
                message: body,
                magic_packet_sent: false,
                mac_address: state.mac_address.clone(),
                error: Some(e.to_string()),
            }),
        ),
    }
}

fn has_valid_session(headers: &HeaderMap, state: &AppState) -> bool {
    headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .into_iter()
        .flat_map(|cookies| cookies.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='))
        .any(|(name, value)| name == "wake_session" && value == state.session_token)
}

fn create_session_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
