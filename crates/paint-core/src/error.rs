use thiserror::Error;

/// paint-core 全体で使うエラー型。`code()` が CLI の JSON エラーコードになる。
#[derive(Debug, Error)]
pub enum PaintError {
    #[error("project file not found: {path}")]
    FileNotFound { path: String },

    #[error("invalid project format: {reason}")]
    InvalidFormat { reason: String },

    #[error("{message}")]
    OutOfBounds { message: String },

    #[error("unknown layer: {name}")]
    UnknownLayer { name: String },

    #[error("unknown color name: {name}")]
    UnknownColor { name: String },

    #[error("nothing to undo")]
    NothingToUndo,

    #[error("nothing to redo")]
    NothingToRedo,

    #[error("unknown checkpoint: {name}")]
    UnknownCheckpoint { name: String },

    #[error("unknown region: {name}")]
    UnknownRegion { name: String },

    #[error("duplicate name: {name}")]
    DuplicateName { name: String },

    #[error("{message}")]
    InvalidArgument { message: String },

    #[error("color {color} is not in the locked palette")]
    PaletteViolation { color: String },

    /// batch実行の途中失敗。エラーコードは元エラーのものを引き継ぐ。
    #[error("operation {index} ({command}) failed: {source}")]
    BatchFailed {
        index: usize,
        command: String,
        #[source]
        source: Box<PaintError>,
    },

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl PaintError {
    /// CLI応答に載せる機械可読エラーコード。
    pub fn code(&self) -> &'static str {
        match self {
            PaintError::FileNotFound { .. } => "FILE_NOT_FOUND",
            PaintError::InvalidFormat { .. } => "INVALID_FORMAT",
            PaintError::OutOfBounds { .. } => "OUT_OF_BOUNDS",
            PaintError::UnknownLayer { .. } => "UNKNOWN_LAYER",
            PaintError::UnknownColor { .. } => "UNKNOWN_COLOR",
            PaintError::NothingToUndo => "NOTHING_TO_UNDO",
            PaintError::NothingToRedo => "NOTHING_TO_REDO",
            PaintError::UnknownCheckpoint { .. } => "UNKNOWN_CHECKPOINT",
            PaintError::UnknownRegion { .. } => "UNKNOWN_REGION",
            PaintError::DuplicateName { .. } => "DUPLICATE_NAME",
            PaintError::InvalidArgument { .. } => "INVALID_ARGUMENT",
            PaintError::PaletteViolation { .. } => "PALETTE_VIOLATION",
            PaintError::BatchFailed { source, .. } => source.code(),
            PaintError::Io(_) => "IO_ERROR",
        }
    }

    pub fn out_of_bounds(message: impl Into<String>) -> Self {
        PaintError::OutOfBounds {
            message: message.into(),
        }
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        PaintError::InvalidArgument {
            message: message.into(),
        }
    }

    pub fn invalid_format(reason: impl Into<String>) -> Self {
        PaintError::InvalidFormat {
            reason: reason.into(),
        }
    }
}

pub type Result<T> = std::result::Result<T, PaintError>;
