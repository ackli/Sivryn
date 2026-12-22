use axum::Json;
use axum::extract::State;
use sivryn_protocol::api::{GifConfig, InstanceInfo};

use crate::AppState;
use crate::auth::AuthUser;

pub async fn info(State(state): State<AppState>) -> Json<InstanceInfo> {
    Json(InstanceInfo {
        name: state.config.instance_name.clone(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        registration: state.config.registration,
        oidc_enabled: state.config.oidc.is_some(),
    })
}

/// The GIF search of this instance, for signed-in clients.
pub async fn gifs(State(state): State<AppState>, _: AuthUser) -> Json<GifConfig> {
    Json(state.config.gifs.clone())
}
