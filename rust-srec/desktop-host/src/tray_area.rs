//! Whether the Linux desktop shows tray icons.
//!
//! Some desktops, such as GNOME without an extension, show none. A window that
//! hides there could not be opened from the tray again.

use std::sync::Arc;

use futures::{FutureExt, StreamExt};
use zbus::proxy::CacheProperties;
use zbus::{Connection, Proxy};

use crate::host::HostState;
use crate::protocol::Event;

const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";

/// Tell the shell now and after every change, because an app that starts with
/// the session is often up before the panel is.
pub(crate) async fn report(state: Arc<HostState>) {
    let mut reported = None;
    let watched = watch(|shown| {
        if reported.replace(shown) != Some(shown) {
            state.emit(&Event::TrayArea { shown });
        }
    })
    .await;
    if let Err(error) = watched {
        tracing::info!(%error, "Cannot tell whether the desktop shows tray icons");
    }
    // Without the session bus nothing can be put into a tray either.
    if reported != Some(false) {
        state.emit(&Event::TrayArea { shown: false });
    }
}

/// Runs until the session bus closes.
async fn watch(mut found: impl FnMut(bool)) -> zbus::Result<()> {
    let bus = Connection::session().await?;
    let watcher: Proxy<'_> = zbus::proxy::Builder::new(&bus)
        .destination(WATCHER_NAME)?
        .path(WATCHER_PATH)?
        .interface(WATCHER_NAME)?
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let mut changes = futures::stream::select(
        watcher.receive_owner_changed().await?.map(|_| ()),
        watcher.receive_all_signals().await?.map(|_| ()),
    );
    loop {
        // Fails while nothing owns the name.
        let shown = watcher
            .get_property::<bool>("IsStatusNotifierHostRegistered")
            .await
            .unwrap_or(false);
        found(shown);
        if changes.next().await.is_none() {
            return Ok(());
        }
        // Several signals often arrive together; one look answers them all.
        while changes.next().now_or_never().flatten().is_some() {}
    }
}
