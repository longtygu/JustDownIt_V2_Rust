pub mod automation;
pub mod download;
pub mod enums;
pub mod settings;

pub use automation::{ByteRange, CategoryRule, DownloadLogEntry, DownloadQueue};
pub use download::{
    ChunkSnapshot, DownloadChunk, DownloadItem, DownloadProgressSnapshot, DownloadRequest,
    EngineSnapshot, HashVerificationResult, ProbeResult, ProxyConfig,
};
pub use enums::{
    AuthType, CategoryRuleType, ChunkState, DownloadPerformanceMode, DownloadProtocol,
    DownloadStatus, HashAlgorithmType, PostCompletionAction, PostProcessActionType, PowerSource,
    ProxyType,
};
pub use settings::{
    CustomPostProcessRule, PerformanceModeProfile, PerformanceModeProfiles, PortableSettings,
    SiteRule,
};
