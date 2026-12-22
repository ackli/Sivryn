//! Invites: a code that says which invite it is, and a generated password that
//! lets someone in. Both are in the link, `https://host/CODE#PASSWORD`; the part
//! after `#` never reaches the server until the client joins with it.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use chrono::{DateTime, Duration, Utc};
use rand::RngExt;
use sha2::{Digest, Sha256};
use sivryn_protocol::api::{
    AcceptInviteRequest, CreateInviteRequest, GuildWithChannels, InviteCreated, InviteGuild, InvitePreview,
    InviteSummary,
};
use sivryn_protocol::gateway::{Audience, Event};
use sivryn_protocol::permissions::Permissions;
use sivryn_protocol::{GuildId, InviteId, UserId};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, random_token};
use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::limit::ClientIp;

const DEFAULT_HOURS: u32 = 7 * 24;
const MAX_HOURS: u32 = 30 * 24;
const DEFAULT_GUILD_USES: u32 = 10;
const MAX_USES: u32 = 100;

/// Letters and digits that can't be mistaken for each other.
const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789";

/// A password like `h7Kqz-Wm3xT-p9RfB-2nVcY`, about 116 bits.
fn generate_password() -> String {
    let mut rng = rand::rng();
    let groups: Vec<String> =
        (0..4).map(|_| (0..5).map(|_| char::from(ALPHABET[rng.random_range(0..ALPHABET.len())])).collect()).collect();
    groups.join("-")
}

fn password_hash(password: &str) -> Vec<u8> {
    Sha256::digest(password.trim().as_bytes()).to_vec()
}

async fn create(
    state: &AppState,
    guild: Option<GuildId>,
    by: UserId,
    req: CreateInviteRequest,
    default_uses: u32,
) -> ApiResult<Json<InviteCreated>> {
    let hours = req.max_age_hours.unwrap_or(DEFAULT_HOURS);
    let max_uses = req.max_uses.unwrap_or(default_uses);
    if !(1..=MAX_HOURS).contains(&hours) || !(1..=MAX_USES).contains(&max_uses) {
        return Err(ApiError::BadRequest(format!(
            "invites last 1 to {MAX_HOURS} hours and allow 1 to {MAX_USES} uses"
        )));
    }
    let code = random_token()[..12].to_owned();
    let password = generate_password();
    let expires_at = Utc::now() + Duration::hours(hours.into());
    sqlx::query(
        "INSERT INTO invites (id, code, guild_id, created_by, max_uses, expires_at, secret_hash)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(InviteId::new().0)
    .bind(&code)
    .bind(guild.map(|g| g.0))
    .bind(by.0)
    .bind(max_uses as i32)
    .bind(expires_at)
    .bind(password_hash(&password))
    .execute(&state.db)
    .await?;
    Ok(Json(InviteCreated { code, password, expires_at, max_uses }))
}

/// Creates an instance invite (single use by default) that allows registration
/// when the instance is invite-only. Admins only.
pub async fn create_for_instance(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<Option<CreateInviteRequest>>,
) -> ApiResult<Json<InviteCreated>> {
    if !db::user(&state.db, auth.id).await?.is_admin {
        return Err(ApiError::Forbidden);
    }
    create(&state, None, auth.id, req.unwrap_or_default(), 1).await
}

pub async fn create_for_guild(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(guild_id): Path<GuildId>,
    Json(req): Json<Option<CreateInviteRequest>>,
) -> ApiResult<Json<InviteCreated>> {
    db::require(&state.db, guild_id, auth.id, Permissions::CREATE_INVITE).await?;
    create(&state, Some(guild_id), auth.id, req.unwrap_or_default(), DEFAULT_GUILD_USES).await
}

/// Whose invites `user` may see and cancel: everyone's (`None`) when managing
/// the guild, otherwise their own.
async fn manageable(state: &AppState, guild: GuildId, user: UserId) -> ApiResult<Option<Uuid>> {
    let permissions = db::guild_permissions(&state.db, guild, user).await?.ok_or(ApiError::NotFound)?;
    Ok((!permissions.allows(Permissions::MANAGE_GUILD)).then_some(user.0))
}

/// The guild's invites that still work, newest first.
pub async fn list(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(guild_id): Path<GuildId>,
) -> ApiResult<Json<Vec<InviteSummary>>> {
    let only = manageable(&state, guild_id, auth.id).await?;
    let rows: Vec<(String, Uuid, i32, i32, DateTime<Utc>)> = sqlx::query_as(
        "SELECT code, created_by, uses, max_uses, expires_at FROM invites
         WHERE guild_id = $1 AND ($2::uuid IS NULL OR created_by = $2)
           AND secret_hash IS NOT NULL AND uses < max_uses AND expires_at > now()
         ORDER BY created_at DESC",
    )
    .bind(guild_id.0)
    .bind(only)
    .fetch_all(&state.db)
    .await?;
    let invites = rows.into_iter().map(|(code, by, uses, max_uses, expires_at)| InviteSummary {
        code,
        created_by: UserId(by),
        uses: uses as u32,
        max_uses: max_uses as u32,
        expires_at,
    });
    Ok(Json(invites.collect()))
}

/// Cancels an invite: from now on it lets nobody in.
pub async fn cancel(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((guild_id, code)): Path<(GuildId, String)>,
) -> ApiResult<StatusCode> {
    let only = manageable(&state, guild_id, auth.id).await?;
    let gone =
        sqlx::query("DELETE FROM invites WHERE guild_id = $1 AND code = $2 AND ($3::uuid IS NULL OR created_by = $3)")
            .bind(guild_id.0)
            .bind(code)
            .bind(only)
            .execute(&state.db)
            .await?;
    if gone.rows_affected() == 0 { Err(ApiError::NotFound) } else { Ok(StatusCode::NO_CONTENT) }
}

/// Uses an invite once if code and password match and it is still valid.
/// Returns the guild it joins (`None` for an instance invite). Which part was
/// wrong is never said.
pub async fn redeem(db: &mut PgConnection, code: &str, password: &str) -> ApiResult<Option<GuildId>> {
    let row: Option<(Option<Uuid>,)> = sqlx::query_as(
        "UPDATE invites SET uses = uses + 1
         WHERE code = $1 AND secret_hash = $2
           AND (max_uses IS NULL OR uses < max_uses)
           AND (expires_at IS NULL OR expires_at > now())
         RETURNING guild_id",
    )
    .bind(code)
    .bind(password_hash(password))
    .fetch_optional(db)
    .await?;
    Ok(row.ok_or(ApiError::InvalidInvite)?.0.map(GuildId))
}

pub async fn accept(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    auth: AuthUser,
    Path(code): Path<String>,
    Json(req): Json<AcceptInviteRequest>,
) -> ApiResult<Json<GuildWithChannels>> {
    let attempt = state.limiter.begin(ip)?;
    let mut tx = state.db.begin().await?;
    let guild_id = redeem(&mut tx, &code, &req.password).await?.ok_or(ApiError::InvalidInvite)?;
    attempt.succeeded();

    let (banned,): (bool,) =
        sqlx::query_as("SELECT EXISTS (SELECT 1 FROM guild_bans WHERE guild_id = $1 AND user_id = $2)")
            .bind(guild_id.0)
            .bind(auth.id.0)
            .fetch_one(&mut *tx)
            .await?;
    if banned {
        return Err(ApiError::Forbidden);
    }

    let inserted = sqlx::query("INSERT INTO guild_members (guild_id, user_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
        .bind(guild_id.0)
        .bind(auth.id.0)
        .execute(&mut *tx)
        .await?;
    if inserted.rows_affected() > 0 {
        tx.commit().await?;
        let user = db::user(&state.db, auth.id).await?;
        state.events.publish(Audience::Guild(guild_id), Event::MemberJoin { guild_id, user: user.into() });
    } else {
        // Already a member: that doesn't use up the invite.
        tx.rollback().await?;
    }

    let guild = db::guild(&state.db, guild_id).await?;
    Ok(Json(super::guilds::guild_for(&state, guild, auth.id).await?))
}

/// What a still valid invite leads to, for link pages and the client; no sign-in needed.
pub async fn show(State(state): State<AppState>, Path(code): Path<String>) -> ApiResult<Json<InvitePreview>> {
    Ok(Json(preview(&state, &code).await?.ok_or(ApiError::NotFound)?))
}

/// The preview of `code`, or `None` when it is unknown, used up or expired.
pub async fn preview(state: &AppState, code: &str) -> ApiResult<Option<InvitePreview>> {
    let row: Option<(Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT g.name, (SELECT count(*) FROM guild_members m WHERE m.guild_id = g.id)
         FROM invites i LEFT JOIN guilds g ON g.id = i.guild_id
         WHERE i.code = $1 AND i.secret_hash IS NOT NULL
           AND (i.max_uses IS NULL OR i.uses < i.max_uses)
           AND (i.expires_at IS NULL OR i.expires_at > now())",
    )
    .bind(code)
    .fetch_optional(&state.db)
    .await?;
    Ok(row.map(|(name, members)| InvitePreview {
        instance_name: state.config.instance_name.clone(),
        guild: name.map(|name| InviteGuild { name, member_count: members.unwrap_or(0) }),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_long_random_and_readable() {
        let password = generate_password();
        assert_ne!(password, generate_password());
        assert_eq!(password.len(), 23);
        assert_eq!(password.split('-').count(), 4);
        assert!(password.bytes().all(|b| b == b'-' || ALPHABET.contains(&b)));
        // Pasting it with spaces around works.
        assert_eq!(password_hash(&format!(" {password}\n")), password_hash(&password));
    }
}
