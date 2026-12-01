//! RFC 9457 problem documents with a closed set of codes.
//!
//! Every error response a flexpool daemon sends is `application/problem+json` with a `code` from
//! [`ErrorCode`] and a `type` URI that resolves to a documentation page explaining the cause and
//! the fix. Internal error text never reaches the client: it is logged with the request id.

use axum::Json;
use axum::response::{IntoResponse, Response};
use http::{HeaderValue, StatusCode, header};
use serde::Serialize;

/// The media type of problem documents.
pub const PROBLEM_JSON: &str = "application/problem+json";

/// Every error a flexpool daemon can answer with. Adding one means adding its documentation page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ErrorCode {
    /// The request is malformed or asks for something the daemon cannot do.
    InvalidRequest,
    /// The request lacks valid credentials.
    Unauthorized,
    /// No such path.
    NotFound,
    /// The path exists but not for this method.
    MethodNotAllowed,
    /// The request body exceeds the limit.
    PayloadTooLarge,
    /// The request took longer than the limit.
    Timeout,
    /// The data asked for is not known yet at the current instant (e.g. prices before publication).
    NotYetKnown,
    /// The request is valid but conflicts with the current state (trading halted, gate passed,
    /// a pre-trade limit breached).
    Conflict,
    /// Too many requests in flight.
    Overloaded,
    /// Anything that went wrong on our side.
    Internal,
}

impl ErrorCode {
    /// Every code, for documentation checks.
    pub const ALL: [Self; 10] = [
        Self::InvalidRequest,
        Self::Unauthorized,
        Self::NotFound,
        Self::MethodNotAllowed,
        Self::PayloadTooLarge,
        Self::Timeout,
        Self::NotYetKnown,
        Self::Conflict,
        Self::Overloaded,
        Self::Internal,
    ];

    /// The code as it appears in `code` and in the `type` URI.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid-request",
            Self::Unauthorized => "unauthorized",
            Self::NotFound => "not-found",
            Self::MethodNotAllowed => "method-not-allowed",
            Self::PayloadTooLarge => "payload-too-large",
            Self::Timeout => "timeout",
            Self::NotYetKnown => "not-yet-known",
            Self::Conflict => "conflict",
            Self::Overloaded => "overloaded",
            Self::Internal => "internal",
        }
    }

    /// HTTP status.
    #[must_use]
    pub const fn status(self) -> StatusCode {
        match self {
            Self::InvalidRequest => StatusCode::BAD_REQUEST,
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::MethodNotAllowed => StatusCode::METHOD_NOT_ALLOWED,
            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::Timeout => StatusCode::REQUEST_TIMEOUT,
            Self::NotYetKnown => StatusCode::TOO_EARLY,
            Self::Conflict => StatusCode::CONFLICT,
            Self::Overloaded => StatusCode::SERVICE_UNAVAILABLE,
            Self::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// Short human title.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::InvalidRequest => "Invalid request",
            Self::Unauthorized => "Unauthorized",
            Self::NotFound => "Not found",
            Self::MethodNotAllowed => "Method not allowed",
            Self::PayloadTooLarge => "Payload too large",
            Self::Timeout => "Request timed out",
            Self::NotYetKnown => "Not yet known",
            Self::Conflict => "Conflicts with the current state",
            Self::Overloaded => "Service overloaded",
            Self::Internal => "Internal error",
        }
    }

    /// The code for an error status produced by a layer or the router, if one fits.
    #[must_use]
    pub fn for_status(status: StatusCode) -> Self {
        match status {
            StatusCode::BAD_REQUEST
            | StatusCode::UNSUPPORTED_MEDIA_TYPE
            | StatusCode::UNPROCESSABLE_ENTITY => Self::InvalidRequest,
            StatusCode::UNAUTHORIZED => Self::Unauthorized,
            StatusCode::NOT_FOUND => Self::NotFound,
            StatusCode::METHOD_NOT_ALLOWED => Self::MethodNotAllowed,
            StatusCode::PAYLOAD_TOO_LARGE => Self::PayloadTooLarge,
            StatusCode::REQUEST_TIMEOUT => Self::Timeout,
            StatusCode::TOO_EARLY => Self::NotYetKnown,
            StatusCode::CONFLICT => Self::Conflict,
            StatusCode::SERVICE_UNAVAILABLE | StatusCode::TOO_MANY_REQUESTS => Self::Overloaded,
            _ => Self::Internal,
        }
    }
}

/// An RFC 9457 problem document.
#[derive(Debug, Clone, Serialize)]
pub struct Problem {
    /// URI of the documentation page for this code.
    #[serde(rename = "type")]
    pub kind: String,
    /// Short title.
    pub title: &'static str,
    /// HTTP status.
    pub status: u16,
    /// Stable code.
    pub code: ErrorCode,
    /// The request id, also in the `x-request-id` header and in our logs.
    pub request_id: String,
    /// Client-facing detail — only ever set for client errors.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Extension member for `not-yet-known`: when the data becomes known (RFC 3339).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_at: Option<String>,
}

impl Problem {
    /// A problem for `code`, documented under `docs_base_url`.
    #[must_use]
    pub fn new(code: ErrorCode, docs_base_url: &str, request_id: &str) -> Self {
        Self {
            kind: format!("{docs_base_url}/problems/{}/", code.slug()),
            title: code.title(),
            status: code.status().as_u16(),
            code,
            request_id: request_id.to_owned(),
            detail: None,
            available_at: None,
        }
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut response = (status, Json(self)).into_response();
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(PROBLEM_JSON));
        response
    }
}

/// The internal detail of a failed request, carried as a response extension so the problem
/// middleware can log it with the request id and drop it before the response leaves.
#[derive(Debug, Clone)]
pub struct InternalDetail(pub String);

/// An internal error returned by a handler. Its text is logged, never sent.
#[derive(Debug)]
pub struct Internal(pub String);

impl<E: std::error::Error> From<E> for Internal {
    fn from(error: E) -> Self {
        let mut text = error.to_string();
        let mut source = error.source();
        while let Some(inner) = source {
            text.push_str(": ");
            text.push_str(&inner.to_string());
            source = inner.source();
        }
        Self(text)
    }
}

impl IntoResponse for Internal {
    fn into_response(self) -> Response {
        let mut response = StatusCode::INTERNAL_SERVER_ERROR.into_response();
        response.extensions_mut().insert(InternalDetail(self.0));
        response
    }
}

/// Client-facing detail carried as a response extension; the problem middleware puts it into
/// `detail` (and `available_at`). Only client errors (4xx) and deliberate `overloaded` refusals
/// may carry detail.
#[derive(Debug, Clone)]
pub struct ProblemDetail {
    /// What to change.
    pub detail: String,
    /// For `not-yet-known`: when the data becomes known.
    pub available_at: Option<String>,
}

/// A client error a handler returns: the code and a sentence telling the client what to change.
#[derive(Debug, Clone)]
pub struct ClientError {
    /// The code (must be a 4xx code).
    pub code: ErrorCode,
    /// What to change.
    pub detail: String,
    /// For `not-yet-known`: when the data becomes known (RFC 3339).
    pub available_at: Option<String>,
}

impl ClientError {
    /// A client error.
    #[must_use]
    pub fn new(code: ErrorCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
            available_at: None,
        }
    }

    /// A `not-yet-known` error naming when the data becomes known.
    #[must_use]
    pub fn not_yet_known(detail: impl Into<String>, available_at: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::NotYetKnown,
            detail: detail.into(),
            available_at: Some(available_at.into()),
        }
    }
}

impl IntoResponse for ClientError {
    fn into_response(self) -> Response {
        let status = self.code.status();
        let mut response = status.into_response();
        // A refusal written for the caller ("the outbox is full") keeps its reason even as 503;
        // other server errors never carry detail.
        if status.is_client_error() || self.code == ErrorCode::Overloaded {
            response.extensions_mut().insert(ProblemDetail {
                detail: self.detail,
                available_at: self.available_at,
            });
        }
        response
    }
}
