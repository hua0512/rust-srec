use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::Barrier;

use super::{AuthConfig, AuthError, AuthService};
use crate::api::auth_store::{
    AuthSessionDbModel, RefreshTokenDbModel, RefreshTokenRepository, RefreshTokenRotation,
    SqlxApiKeyRepository, SqlxRefreshTokenRepository, SqlxUserRepository, UserDbModel,
    UserRepository,
};
use crate::api::jwt::JwtService;
use crate::database;

const RAW_TOKEN: &str = "test-rotation-predecessor";

fn token_hash(raw: &str) -> String {
    AuthService::hash_token(raw)
}

fn token(user_id: &str, raw: &str) -> RefreshTokenDbModel {
    RefreshTokenDbModel::new(
        user_id,
        token_hash(raw),
        jiff::Timestamp::now() + jiff::SignedDuration::from_hours(24 * 7),
        Some("test-device".to_string()),
    )
}

/// Both requests read the active predecessor before either is allowed to rotate it.
struct ConcurrentReaders {
    inner: Arc<SqlxRefreshTokenRepository>,
    barrier: Barrier,
}

#[async_trait]
impl RefreshTokenRepository for ConcurrentReaders {
    async fn find_session(
        &self,
        user_id: &str,
        session_id: &str,
    ) -> crate::Result<Option<AuthSessionDbModel>> {
        self.inner.find_session(user_id, session_id).await
    }
    async fn rotate_session(
        &self,
        id: &str,
        replacement: &RefreshTokenDbModel,
        expires_at: i64,
        reuse_grace_ms: i64,
    ) -> crate::Result<RefreshTokenRotation> {
        self.inner
            .rotate_session(id, replacement, expires_at, reuse_grace_ms)
            .await
    }
    async fn revoke_session(&self, user_id: &str, session_id: &str) -> crate::Result<()> {
        self.inner.revoke_session(user_id, session_id).await
    }
    async fn revoke_all_for_active_session(
        &self,
        user_id: &str,
        session_id: &str,
    ) -> crate::Result<()> {
        self.inner
            .revoke_all_for_active_session(user_id, session_id)
            .await
    }
    async fn create(&self, token: &RefreshTokenDbModel) -> crate::Result<()> {
        self.inner.create(token).await
    }

    async fn rotate(
        &self,
        id: &str,
        replacement: &RefreshTokenDbModel,
    ) -> crate::Result<RefreshTokenRotation> {
        self.inner.rotate(id, replacement).await
    }

    async fn find_by_token_hash(&self, hash: &str) -> crate::Result<Option<RefreshTokenDbModel>> {
        let token = self.inner.find_by_token_hash(hash).await?;
        assert!(token.as_ref().is_some_and(|token| !token.is_revoked()));
        self.barrier.wait().await;
        Ok(token)
    }

    async fn find_active_by_user(&self, user_id: &str) -> crate::Result<Vec<RefreshTokenDbModel>> {
        self.inner.find_active_by_user(user_id).await
    }

    async fn revoke(&self, id: &str) -> crate::Result<()> {
        self.inner.revoke(id).await
    }

    async fn revoke_all_for_user(&self, user_id: &str) -> crate::Result<()> {
        self.inner.revoke_all_for_user(user_id).await
    }

    async fn count_active_by_user(&self, user_id: &str) -> crate::Result<i64> {
        self.inner.count_active_by_user(user_id).await
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    pool: sqlx::SqlitePool,
    tokens: Arc<SqlxRefreshTokenRepository>,
    service: AuthService,
    user: UserDbModel,
    predecessor: RefreshTokenDbModel,
}

impl Fixture {
    async fn new(config: AuthConfig, concurrent: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("auth.db");
        srec_sqlite::test_support::write_migrated_database(&path).await;
        let url = format!(
            "sqlite:{}?mode=rwc",
            path.to_string_lossy().replace('\\', "/")
        );
        let pool = database::init_pool_with_size(&url, 4).await.unwrap();
        let users = Arc::new(SqlxUserRepository::new(pool.clone(), pool.clone()));
        let user = UserDbModel::new(
            "rotation-user",
            "unused-password-hash",
            vec!["user".to_string()],
        );
        users.create(&user).await.unwrap();
        let tokens = Arc::new(SqlxRefreshTokenRepository::new(pool.clone(), pool.clone()));
        let predecessor = token(&user.id, RAW_TOKEN);
        tokens.create(&predecessor).await.unwrap();
        let repository: Arc<dyn RefreshTokenRepository> = if concurrent {
            Arc::new(ConcurrentReaders {
                inner: tokens.clone(),
                barrier: Barrier::new(2),
            })
        } else {
            tokens.clone()
        };
        let service = AuthService::new(
            users,
            repository,
            Arc::new(SqlxApiKeyRepository::new(pool.clone(), pool.clone())),
            Arc::new(
                JwtService::new("test-secret-key-32-chars-long!!", "test", "test", Some(900))
                    .unwrap(),
            ),
            config,
        );
        Self {
            _dir: dir,
            pool,
            tokens,
            service,
            user,
            predecessor,
        }
    }

    async fn predecessor(&self) -> RefreshTokenDbModel {
        self.tokens
            .find_by_token_hash(&token_hash(RAW_TOKEN))
            .await
            .unwrap()
            .unwrap()
    }

    async fn total_tokens(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM refresh_tokens WHERE user_id = ?")
            .bind(&self.user.id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

async fn age_consumption(fixture: &Fixture, raw: &str, age_ms: i64) {
    sqlx::query("UPDATE refresh_tokens SET revoked_at = ? WHERE token_hash = ?")
        .bind(database::time::now_ms() - age_ms)
        .bind(token_hash(raw))
        .execute(&fixture.pool)
        .await
        .unwrap();
}

async fn is_active(fixture: &Fixture, raw: &str) -> bool {
    let stored = fixture
        .tokens
        .find_by_token_hash(&token_hash(raw))
        .await
        .unwrap();
    !stored.unwrap().is_revoked()
}

#[tokio::test]
async fn concurrent_refresh_without_grace_closes_the_configured_sessions() {
    for (revoke_all, other_session_stays) in [(false, true), (true, false)] {
        let config = AuthConfig {
            refresh_token_reuse_grace_secs: 0,
            revoke_all_on_refresh_token_reuse: revoke_all,
            ..AuthConfig::default()
        };
        let fixture = Fixture::new(config, true).await;
        fixture
            .tokens
            .create(&token(&fixture.user.id, "other-session"))
            .await
            .unwrap();
        let (first, second) = refresh_twice(&fixture).await;
        let (winner, loser) = match first {
            Ok(winner) => (winner, second),
            Err(error) => (second.unwrap(), Err(error)),
        };
        assert!(matches!(loser, Err(AuthError::TokenRevoked)));
        assert_eq!(
            fixture.total_tokens().await,
            3,
            "one predecessor, one other session, one successor"
        );
        assert!(!is_active(&fixture, RAW_TOKEN).await);
        assert!(!is_active(&fixture, &winner.refresh_token).await);
        assert_eq!(
            is_active(&fixture, "other-session").await,
            other_session_stays
        );
        fixture.pool.close().await;
    }
}

#[tokio::test]
async fn concurrent_refresh_within_grace_leaves_one_usable_token() {
    let fixture = Fixture::new(AuthConfig::default(), true).await;
    let (first, second) = refresh_twice(&fixture).await;
    let (first, second) = (first.unwrap(), second.unwrap());
    assert_ne!(
        is_active(&fixture, &first.refresh_token).await,
        is_active(&fixture, &second.refresh_token).await,
    );
    assert!(!is_active(&fixture, RAW_TOKEN).await);
    fixture.pool.close().await;
}

async fn refresh_twice(
    fixture: &Fixture,
) -> (
    Result<super::AuthResponse, AuthError>,
    Result<super::AuthResponse, AuthError>,
) {
    tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(
            fixture.service.refresh_tokens(RAW_TOKEN),
            fixture.service.refresh_tokens(RAW_TOKEN)
        )
    })
    .await
    .expect("concurrent refreshes must settle")
}

/// A client that never receives a response keeps presenting the token it has.
#[tokio::test]
async fn lost_responses_are_reissued_until_a_replacement_is_used() {
    let fixture = Fixture::new(AuthConfig::default(), false).await;
    let mut issued = Vec::new();
    for _ in 0..3 {
        let response = fixture.service.refresh_tokens(RAW_TOKEN).await.unwrap();
        issued.push(response.refresh_token);
        if issued.len() == 1 {
            age_consumption(&fixture, RAW_TOKEN, 30_000).await;
        }
    }
    let consumed_at = fixture.predecessor().await.revoked_at.unwrap();
    assert!(
        database::time::now_ms() - consumed_at >= 30_000,
        "a reissue must not extend the grace window"
    );
    assert!(!is_active(&fixture, &issued[0]).await);
    assert!(!is_active(&fixture, &issued[1]).await);
    assert!(is_active(&fixture, &issued[2]).await);

    // Using the replacement ends the recovery, but a late duplicate closes nothing.
    let used = fixture.service.refresh_tokens(&issued[2]).await.unwrap();
    assert!(matches!(
        fixture.service.refresh_tokens(RAW_TOKEN).await,
        Err(AuthError::TokenRevoked)
    ));
    assert!(is_active(&fixture, &used.refresh_token).await);

    // Whoever is left with a superseded replacement is a second holder of the session.
    age_consumption(&fixture, &issued[0], 61_000).await;
    assert!(matches!(
        fixture.service.refresh_tokens(&issued[0]).await,
        Err(AuthError::TokenRevoked)
    ));
    assert!(!is_active(&fixture, &used.refresh_token).await);
    fixture.pool.close().await;
}

#[tokio::test]
async fn an_unused_replacement_is_not_reissued_after_the_grace_window() {
    let fixture = Fixture::new(AuthConfig::default(), false).await;
    let lost = fixture.service.refresh_tokens(RAW_TOKEN).await.unwrap();
    age_consumption(&fixture, RAW_TOKEN, 61_000).await;
    assert!(matches!(
        fixture.service.refresh_tokens(RAW_TOKEN).await,
        Err(AuthError::TokenRevoked)
    ));
    assert!(!is_active(&fixture, &lost.refresh_token).await);
    assert_eq!(fixture.total_tokens().await, 2);
    fixture.pool.close().await;
}

#[tokio::test]
async fn replacement_insert_failure_rolls_back_predecessor_consumption() {
    let fixture = Fixture::new(AuthConfig::default(), false).await;
    sqlx::query("CREATE TRIGGER reject_replacement BEFORE INSERT ON refresh_tokens BEGIN SELECT RAISE(FAIL, 'injected insert failure'); END")
        .execute(&fixture.pool).await.unwrap();
    assert!(matches!(
        fixture.service.refresh_tokens(RAW_TOKEN).await,
        Err(AuthError::Database(_))
    ));
    assert!(!fixture.predecessor().await.is_revoked());
    assert_eq!(fixture.total_tokens().await, 1);
    sqlx::query("DROP TRIGGER reject_replacement")
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.service.refresh_tokens(RAW_TOKEN).await.unwrap();
    assert!(fixture.predecessor().await.is_revoked());
    assert_eq!(fixture.total_tokens().await, 2);
    fixture.pool.close().await;
}

#[tokio::test]
async fn rotation_rechecks_expiry_and_revocation_against_database_state() {
    let fixture = Fixture::new(AuthConfig::default(), false).await;
    let replacement = token(&fixture.user.id, "replacement");
    sqlx::query("UPDATE refresh_tokens SET expires_at = ? WHERE id = ?")
        .bind(database::time::now_ms() - 1)
        .bind(&fixture.predecessor.id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(
        fixture
            .tokens
            .rotate(&fixture.predecessor.id, &replacement)
            .await
            .unwrap(),
        RefreshTokenRotation::Expired
    );
    fixture
        .tokens
        .revoke_all_for_user(&fixture.user.id)
        .await
        .unwrap();
    assert!(matches!(
        fixture
            .tokens
            .rotate(&fixture.predecessor.id, &replacement)
            .await
            .unwrap(),
        RefreshTokenRotation::SessionRevoked
    ));
    assert_eq!(
        fixture
            .tokens
            .rotate("missing", &replacement)
            .await
            .unwrap(),
        RefreshTokenRotation::NotFound
    );
    assert_eq!(fixture.total_tokens().await, 1);
    fixture.pool.close().await;
}
