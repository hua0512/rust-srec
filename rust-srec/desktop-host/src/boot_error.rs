use serde::Serialize;

/// Step of the boot, reported while it runs and when it fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BootStage {
    Logging,
    Database,
    Migrations,
    Backend,
    Services,
    ApiServer,
}

impl BootStage {
    fn is_database(self) -> bool {
        matches!(self, Self::Database | Self::Migrations)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BootFailureKind {
    DatabaseBusy,
    PermissionDenied,
    StorageFull,
    DatabaseCorrupt,
    MigrationFailed,
    LoggingFailed,
    ServiceFailed,
    ApiServerFailed,
    Unknown,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct BootFailure {
    pub(crate) stage: BootStage,
    pub(crate) kind: BootFailureKind,
    pub(crate) details: String,
}

impl BootFailure {
    pub(crate) fn new(stage: BootStage, details: impl Into<String>) -> Self {
        let details = details.into();
        let kind = classify_boot_failure(stage, &details);
        Self {
            stage,
            kind,
            details,
        }
    }
}

pub(crate) fn classify_boot_failure(stage: BootStage, details: &str) -> BootFailureKind {
    let normalized = details.to_ascii_lowercase();

    if stage.is_database()
        && [
            "database is locked",
            "database is busy",
            "another rust-srec runtime already owns",
            "(code: 5)",
            "(code: 6)",
        ]
        .iter()
        .any(|needle| normalized.contains(needle))
    {
        return BootFailureKind::DatabaseBusy;
    }

    if [
        "permission denied",
        "access is denied",
        "read-only",
        "readonly",
        "attempt to write a readonly database",
    ]
    .iter()
    .any(|needle| normalized.contains(needle))
    {
        return BootFailureKind::PermissionDenied;
    }

    if ["database or disk is full", "no space left on device"]
        .iter()
        .any(|needle| normalized.contains(needle))
    {
        return BootFailureKind::StorageFull;
    }

    if stage.is_database()
        && [
            "database disk image is malformed",
            "file is not a database",
            "database corruption",
        ]
        .iter()
        .any(|needle| normalized.contains(needle))
    {
        return BootFailureKind::DatabaseCorrupt;
    }

    match stage {
        BootStage::Logging => BootFailureKind::LoggingFailed,
        BootStage::Migrations => BootFailureKind::MigrationFailed,
        BootStage::Backend | BootStage::Services => BootFailureKind::ServiceFailed,
        BootStage::ApiServer => BootFailureKind::ApiServerFailed,
        BootStage::Database => BootFailureKind::Unknown,
    }
}
