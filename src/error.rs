pub type Result<T> = core::result::Result<T, Error>;

pub struct Error {
    inner: Box<ErrorKind>,
    retryable: bool,
}

impl Error {
    pub fn new(kind: ErrorKind) -> Self {
        let retryable = is_retryable_kind(&kind);
        Self {
            inner: Box::new(kind),
            retryable,
        }
    }

    /// Build a generic error that the retry loop may try again.
    pub fn retryable(message: impl Into<String>) -> Self {
        Self {
            inner: Box::new(ErrorKind::VielporkError(message.into())),
            retryable: true,
        }
    }

    /// Build a uniform HTTP status error; transient statuses are retryable.
    pub fn http_status(status: reqwest::StatusCode) -> Self {
        Self {
            inner: Box::new(ErrorKind::VielporkError(format!("HTTP error: {status}"))),
            retryable: is_retryable_status(status.as_u16()),
        }
    }

    pub fn is_retryable(&self) -> bool {
        self.retryable
    }
}

fn is_retryable_status(status: u16) -> bool {
    matches!(status, 408 | 425 | 429 | 500..=599)
}

fn is_retryable_kind(kind: &ErrorKind) -> bool {
    match kind {
        ErrorKind::ReqwestError(error) => {
            if error.is_status() {
                error
                    .status()
                    .is_some_and(|status| is_retryable_status(status.as_u16()))
            } else {
                !(error.is_builder() || error.is_redirect())
            }
        }
        ErrorKind::StdIoError(error) => matches!(
            error.kind(),
            std::io::ErrorKind::Interrupted
                | std::io::ErrorKind::TimedOut
                | std::io::ErrorKind::WouldBlock
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
        ),
        _ => false,
    }
}

impl std::fmt::Debug for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.inner)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.inner)
    }
}

impl std::error::Error for Error {}

impl From<ErrorKind> for Error {
    fn from(kind: ErrorKind) -> Self {
        Self::new(kind)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::new(ErrorKind::StdIoError(e))
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::new(ErrorKind::SerdeJsonError(e))
    }
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Error::new(ErrorKind::ReqwestError(e))
    }
}

impl From<handlebars::RenderError> for Error {
    fn from(e: handlebars::RenderError) -> Self {
        Error::new(ErrorKind::HandlebarsRenderError(e))
    }
}
impl From<chrono::ParseError> for Error {
    fn from(e: chrono::ParseError) -> Self {
        Error::new(ErrorKind::ChronoParseError(e))
    }
}

impl From<tokio::sync::mpsc::error::SendError<crate::base::enums::ProgressEvent>> for Error {
    fn from(e: tokio::sync::mpsc::error::SendError<crate::base::enums::ProgressEvent>) -> Self {
        Error::new(ErrorKind::TokioMpscSendError(e))
    }
}

impl From<tokio::sync::broadcast::error::SendError<crate::base::enums::ProgressEvent>> for Error {
    fn from(
        e: tokio::sync::broadcast::error::SendError<crate::base::enums::ProgressEvent>,
    ) -> Self {
        Error::new(ErrorKind::TokioBroadcastSendError(e))
    }
}

#[cfg(feature = "cli")]
impl From<indicatif::style::TemplateError> for Error {
    fn from(e: indicatif::style::TemplateError) -> Self {
        Error::new(ErrorKind::IndicatifTemplateError(e))
    }
}
impl From<String> for Error {
    fn from(e: String) -> Self {
        Error::new(ErrorKind::VielporkError(e))
    }
}

impl From<&str> for Error {
    fn from(e: &str) -> Self {
        Error::new(ErrorKind::VielporkError(e.to_string()))
    }
}

pub enum ErrorKind {
    VielporkError(String),
    ReqwestError(reqwest::Error),
    StdIoError(std::io::Error),
    SerdeJsonError(serde_json::Error),
    HandlebarsRenderError(handlebars::RenderError),
    ChronoParseError(chrono::ParseError),
    TokioMpscSendError(tokio::sync::mpsc::error::SendError<crate::base::enums::ProgressEvent>),
    TokioBroadcastSendError(
        tokio::sync::broadcast::error::SendError<crate::base::enums::ProgressEvent>,
    ),
    #[cfg(feature = "cli")]
    IndicatifTemplateError(indicatif::style::TemplateError),
}

impl std::fmt::Debug for ErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ErrorKind::VielporkError(e) => write!(f, "{}", e),
            ErrorKind::ReqwestError(e) => write!(f, "{}", e),
            ErrorKind::StdIoError(e) => write!(f, "{}", e),
            ErrorKind::SerdeJsonError(e) => write!(f, "{}", e),
            ErrorKind::HandlebarsRenderError(e) => write!(f, "{}", e),
            ErrorKind::ChronoParseError(e) => write!(f, "{}", e),
            ErrorKind::TokioMpscSendError(e) => write!(f, "TokioMpscSendError: {}", e),
            ErrorKind::TokioBroadcastSendError(e) => write!(f, "TokioBroadcastSendError: {}", e),

            #[cfg(feature = "cli")]
            ErrorKind::IndicatifTemplateError(e) => write!(f, "{}", e),
        }
    }
}

impl std::fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ErrorKind::VielporkError(e) => write!(f, "{}", e),
            ErrorKind::ReqwestError(e) => write!(f, "{}", e),
            ErrorKind::StdIoError(e) => write!(f, "{}", e),
            ErrorKind::SerdeJsonError(e) => write!(f, "{}", e),
            ErrorKind::HandlebarsRenderError(e) => write!(f, "{}", e),
            ErrorKind::ChronoParseError(e) => write!(f, "{}", e),
            ErrorKind::TokioMpscSendError(e) => write!(f, "TokioMpscSendError: {}", e),
            ErrorKind::TokioBroadcastSendError(e) => write!(f, "TokioBroadcastSendError: {}", e),
            #[cfg(feature = "cli")]
            ErrorKind::IndicatifTemplateError(e) => write!(f, "{}", e),
        }
    }
}
