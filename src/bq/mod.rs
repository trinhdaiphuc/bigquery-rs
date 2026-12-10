mod engine;
mod infoschema;
mod jobs;
mod meta;
mod resources;
mod store;
mod tabledata;
mod translate;
pub mod translator;

use axum::{
    Json, Router,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;
use std::sync::Arc;
use tracing::error;

pub use store::Store;

#[derive(Debug)]
pub struct BqError {
    code: u16,
    status: String,
    reason: String,
    message: String,
}

impl BqError {
    fn new(code: u16, status: &'static str, reason: &str, message: impl Into<String>) -> Self {
        Self::raw(code, status.into(), reason, message)
    }

    pub fn raw(code: u16, status: String, reason: &str, message: impl Into<String>) -> Self {
        Self {
            code,
            status,
            reason: reason.into(),
            message: message.into(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(400, "INVALID_ARGUMENT", "invalid", message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(404, "NOT_FOUND", "notFound", message)
    }

    pub fn duplicate(message: impl Into<String>) -> Self {
        Self::new(409, "ALREADY_EXISTS", "duplicate", message)
    }

    pub fn invalid_query(message: impl Into<String>) -> Self {
        Self::new(400, "INVALID_ARGUMENT", "invalidQuery", message)
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(503, "UNAVAILABLE", "backendError", message)
    }

    pub fn with_reason(mut self, reason: &str) -> Self {
        self.reason = reason.into();
        self
    }
}

impl From<anyhow::Error> for BqError {
    fn from(e: anyhow::Error) -> Self {
        Self::new(500, "INTERNAL", "internalError", format!("{e:#}"))
    }
}

impl IntoResponse for BqError {
    fn into_response(self) -> Response {
        if self.code >= 500 {
            error!(code = self.code, message = %self.message, "BigQuery request failed");
        }
        let status = StatusCode::from_u16(self.code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = json!({"error": {
            "code": self.code, "message": self.message, "status": self.status,
            "errors": [{"message": self.message, "domain": "global", "reason": self.reason}],
        }});
        (status, Json(body)).into_response()
    }
}

pub type State = Arc<Store>;

pub fn router(store: State) -> Router {
    resources::routes()
        .merge(tabledata::routes())
        .merge(jobs::routes())
        .with_state(store)
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, BqError> + Send + 'static,
) -> Result<T, BqError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| BqError::from(anyhow::Error::from(e)))?
}

fn unported(what: &str) -> Response {
    let e = BqError::new(
        501,
        "UNIMPLEMENTED",
        "notImplemented",
        format!("{what} is not ported yet"),
    );
    e.into_response()
}
