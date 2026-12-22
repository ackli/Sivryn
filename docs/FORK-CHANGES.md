# What this fork changes

This fork is based on [RTBGG/Sivryn](https://github.com/RTBGG/Sivryn) (commit `44ec81d`, after
release `v0.1.0-alpha.23`). This page explains every change and the reason for it. The
[CHANGELOG](../CHANGELOG.md) has the short version under "Unreleased".

## Read this before installing

- **Server and clients belong together.** The original project's client can't use this fork's
  invites.
- **Build the server image.** `deploy/docker-compose.yml` names the image published by the original
  project, so use `docker compose up -d --build`. Without `--build` you get the original server.
- **Build the client from source too.** Automatic updates and the download button on the instance's
  page come from the original project. `SIVRYN_DOWNLOAD_REPO=` (empty) in `deploy/.env` hides the
  button. To publish your own releases, also change `REPO` and `RELEASES_API` in
  `apps/desktop/src/updater.rs`.
- **Invites made before the update stop working.** Create new ones.
- **The first account becomes the instance's admin.** Register it before sharing the address.

## Invites

| | Original | This fork |
|---|---|---|
| To get in | the link | the link, or the link and a password sent separately |
| Valid for | no limit | 1 hour to 30 days, 1 day unless changed |
| People | no limit | 1 to 100, 1 unless changed |
| Cancelling | not possible | from the invite dialog |
| Stored on the server | the code | the code and a SHA-256 hash of the password |
| Wrong attempts | no limit | 20 per IP address in 10 minutes |

### How the link works

`https://chat.example.com/CODE#PASSWORD`

- **The code** says which invite it is. It is part of the address, so it ends up in server logs and
  link previews. It is treated as public.
- **The password** (about 116 random bits) is what lets someone in. Browsers don't send the part
  after `#` to servers, so it stays out of their logs. The server only gets it when someone joins,
  and only keeps a hash: a copy of the database doesn't let anyone in.

Whoever sees the whole link can join as long as it works, which is why an invite is for one person
and one day unless changed. For sensitive cases, "Send the password separately" leaves the
password out of the link. That only helps if it is sent some other way.

### Who can do what

- Creating an invite takes the "create invites" permission.
- Members see and cancel their own invites; those who manage the server see and cancel all of them.
- When someone is kicked, banned or leaves, their invites end too, so they can't be used to get
  back in.
- Opening a link never joins by itself: web pages can open such links, so the client asks first.
- The client keeps invite links out of its log and only sends an invite's password to the instance
  the link names.

### Known limits

- The code alone shows the server's name and its number of members.
- The password stays in the browser history of whoever opens the link, until the invite ends.
- The defaults above are the client's. Created through the API without limits, a server invite lasts
  7 days for 10 people.
- Invites to the instance itself (registration without joining a server) can only be created
  through the API and can't be listed or cancelled yet.

Code: `crates/sivryn-server/src/routes/invites.rs`, `limit.rs`, migration `0007`, and
`apps/desktop/src/links.rs`, `ui/invites.rs`.

## Accounts and sign-in

- Failed sign-ins count towards the same limit per IP address.
- Response times no longer reveal whether a username exists.
- A reverse proxy other than the included Caddy has to pass the client's address in
  `X-Forwarded-For`.

## Calls and network

- **All voice channels are end-to-end encrypted.** Before, only direct messages and groups were. The
  migration turns it on for existing channels.
- **Fixed key changes during a call.** The new key went into a slot LiveKit doesn't encrypt with, so
  someone joining after a change couldn't hear the others. `crates/sivryn-media/examples/e2ee.rs`
  checks this against a real LiveKit server: the right key hears the call, a wrong one doesn't.
- **Call tokens last 2 minutes** instead of 10, so someone removed can't reuse one for long.
- **The client refuses unencrypted addresses** (`http://`, `ws://`) except on its own computer.
  Testing across a local network therefore needs HTTPS.
- **Public ports:** 80, 443, `7881/tcp` and `7882/udp`. Caddy no longer exposes LiveKit's admin API,
  and the database is on an internal network.
- The server refuses to start with the example secrets.

## GIFs

- A **GIF** button next to the emoji button: trending GIFs and GIPHY search.
- **Favorites:** a star on every GIF, in the picker and in messages, and a tab for them. Only links
  are kept, on the computer rather than the account.
- **Needs a key:** `SIVRYN_GIPHY_API_KEY` in `deploy/.env`, from
  [developers.giphy.com](https://developers.giphy.com). A new key allows 100 calls per hour for the
  whole instance. Signed-in people can find out the key, because GIPHY wants every client to call it
  directly.
- **Privacy:** the GIF's link travels inside the encrypted message, but GIPHY sees the IP address of
  everyone who displays it. The setting "Load GIFs automatically" can be turned off to load them
  only after a click.
- Only GIPHY's media servers are contacted: a message can't make clients contact another server by
  posing as a GIF.

## Testing locally

`deploy/docker-compose.local.yml` and `deploy/livekit.local.yaml` run a test instance at
`http://127.0.0.1:8080` without a domain or HTTPS. It needs a `deploy/.env` first, which
`deploy/setup.sh` creates with random secrets:

```sh
cd deploy
docker compose -f docker-compose.yml -f docker-compose.local.yml up -d --build
```
