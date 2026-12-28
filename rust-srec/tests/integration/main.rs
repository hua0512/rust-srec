//! Database and repository integration tests on real SQLite.
//!
//! These live in one test binary because every binary under `tests/` links
//! the whole `rust_srec` library; separate files each pay that link after
//! every library edit. Add new suites as modules here rather than as new
//! top-level `tests/*.rs` files.

mod account_token_contracts;
mod bigo_mint_token_migration;
mod cancelled_streamer_migration;
mod cloud_recipe_subtitles_migration;
mod command_preset_repair_migration;
mod credential_profile_contracts;
mod credential_profile_migration;
mod credential_profile_owner_deletion;
mod database_index_budget;
mod database_mutation_atomicity;
mod default_preset_repair_migration;
mod domain_boundaries;
mod engine_reference_migration;
mod filter_timezone_migration;
mod integration_tests;
mod job_claim_rank;
mod literal_database_search;
mod merge_recipe_migration;
mod mesio_buffer_size_migration;
mod mesio_cache_settings_migration;
mod migration_progress;
mod outbox_migration_and_drainer;
mod platform_metadata;
mod preset_template_timestamps;
mod proxy_route_migration;
mod recorder_store;
mod restored_preset_repair_migration;
mod retired_notification_subscription_migration;
mod schema_mirrors;
mod sqlite_claim_stress;
mod streamer_check_delay_migration;
mod timestamp_contract_inventory;
