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
#[serde(rename_all = "camelCase")]
pub(crate) struct BootFailure {
    pub(crate) stage: BootStage,
    pub(crate) kind: BootFailureKind,
    title: String,
    message: String,
    pub(crate) details: String,
}

impl BootFailure {
    pub(crate) fn new(stage: BootStage, details: impl Into<String>) -> Self {
        let details = details.into();
        let kind = classify_boot_failure(stage, &details);
        let (title, message) = boot_failure_copy(kind);

        Self {
            stage,
            kind,
            title: title.to_string(),
            message: message.to_string(),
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

fn boot_failure_copy(kind: BootFailureKind) -> (&'static str, &'static str) {
    match kind {
        BootFailureKind::DatabaseBusy => (
            "The database is temporarily unavailable",
            "Another process is using the application database. Close other Rust-Srec windows or database tools, then restart.",
        ),
        BootFailureKind::PermissionDenied => (
            "Rust-Srec cannot access its files",
            "Check the application data folder permissions and security software, then restart.",
        ),
        BootFailureKind::StorageFull => (
            "There is not enough free disk space",
            "Free some space on the drive containing the application data, then restart.",
        ),
        BootFailureKind::DatabaseCorrupt => (
            "The database may be damaged",
            "Do not delete the database. Open the data folder and make a backup before attempting recovery.",
        ),
        BootFailureKind::MigrationFailed => (
            "The database could not be upgraded",
            "Review the logs before restarting. The existing database has not been reset.",
        ),
        BootFailureKind::LoggingFailed => (
            "Logging could not start",
            "Check that the log folder is writable and that the drive has free space.",
        ),
        BootFailureKind::ServiceFailed => (
            "A desktop service could not start",
            "Restart the application. If the problem continues, copy the details and review the logs.",
        ),
        BootFailureKind::ApiServerFailed => (
            "The local API could not start",
            "Restart the application. If the problem continues, review the logs for the underlying service error.",
        ),
        BootFailureKind::Unknown => (
            "Rust-Srec could not finish starting",
            "Restart the application. If the problem continues, copy the details and review the logs.",
        ),
    }
}
