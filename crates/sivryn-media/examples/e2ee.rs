//! Checks call encryption against a real LiveKit server, without any audio
//! device: Alice sends a tone, the key changes, then Bob joins with the new key
//! and Eve with a wrong one. Alice and Bob must hear each other's side of it,
//! Eve must not:
//! `LIVEKIT_URL=ws://127.0.0.1:7880 LIVEKIT_API_KEY=… LIVEKIT_API_SECRET=… cargo run -p sivryn-media --example e2ee`

use std::borrow::Cow;
use std::time::Duration;

use futures::StreamExt;
use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::prelude::*;
use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_source::{AudioSourceOptions, RtcAudioSource};
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit_api::access_token::{AccessToken, VideoGrants};
use tokio::sync::mpsc::UnboundedReceiver;

const RATE: u32 = 48_000;

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set"))
}

async fn join(room: &str, who: &str, key: &[u8]) -> (Room, UnboundedReceiver<RoomEvent>, KeyProvider) {
    let grants = VideoGrants { room_join: true, room: room.into(), ..Default::default() };
    let token = AccessToken::with_api_key(&var("LIVEKIT_API_KEY"), &var("LIVEKIT_API_SECRET"))
        .with_identity(who)
        .with_grants(grants)
        .to_jwt()
        .expect("token");
    let key_provider = KeyProvider::with_shared_key(KeyProviderOptions::default(), key.to_vec());
    let mut options = RoomOptions::default();
    options.encryption = Some(E2eeOptions { encryption_type: EncryptionType::Gcm, key_provider: key_provider.clone() });
    let (room, events) = Room::connect(&var("LIVEKIT_URL"), &token, options).await.expect("connect");
    room.e2ee_manager().set_enabled(true);
    (room, events, key_provider)
}

/// How loud the 440 Hz tone arrives over two seconds (0 to 1).
async fn tone_level(events: &mut UnboundedReceiver<RoomEvent>) -> f32 {
    let track = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let RoomEvent::TrackSubscribed { track: RemoteTrack::Audio(t), .. } = events.recv().await.expect("event")
            {
                return t;
            }
        }
    })
    .await
    .expect("the tone's track arrives");
    let mut stream = NativeAudioStream::new(track.rtc_track(), RATE as i32, 1);
    let mut heard: Vec<f32> = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(4), async {
        while let Some(frame) = stream.next().await {
            heard.extend(frame.data.iter().map(|s| f32::from(*s) / 32768.0));
        }
    })
    .await;
    // The first two seconds are for the connection to settle.
    let x = &heard[(RATE as usize * 2).min(heard.len())..];
    let step = std::f32::consts::TAU * 440.0 / RATE as f32;
    let (re, im) = x.iter().enumerate().fold((0.0, 0.0), |(re, im), (i, v)| {
        let phase = step * (i % RATE as usize) as f32;
        (re + v * phase.cos(), im + v * phase.sin())
    });
    2.0 * f32::hypot(re, im) / x.len().max(1) as f32
}

#[tokio::main]
async fn main() {
    let room = format!("e2ee-check-{}", std::process::id());
    let (alice, _alice_events, alice_keys) = join(&room, "alice", b"first key").await;

    let source = NativeAudioSource::new(AudioSourceOptions::default(), RATE, 1, 100);
    let track = LocalAudioTrack::create_audio_track("tone", RtcAudioSource::Native(source.clone()));
    let options = TrackPublishOptions { source: TrackSource::Microphone, ..Default::default() };
    alice.local_participant().publish_track(LocalTrack::Audio(track), options).await.expect("publish");
    tokio::spawn(async move {
        let mut n = 0usize;
        loop {
            let data: Vec<i16> = (0..RATE as usize / 100)
                .map(|i| {
                    let t = ((n + i) % RATE as usize) as f32 / RATE as f32;
                    ((t * 440.0 * std::f32::consts::TAU).sin() * 8000.0) as i16
                })
                .collect();
            n += data.len();
            let frame = AudioFrame {
                samples_per_channel: data.len() as u32,
                data: Cow::Owned(data),
                sample_rate: RATE,
                num_channels: 1,
            };
            source.capture_frame(&frame).await.expect("capture");
        }
    });
    tokio::time::sleep(Duration::from_secs(1)).await;

    // As `VoiceCall::update_media_key` does; SLOT=1 shows what other slots do.
    let slot = std::env::var("SLOT").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    alice_keys.set_shared_key(b"second key".to_vec(), slot);

    let (_bob, mut bob_events, _) = join(&room, "bob", b"second key").await;
    let (_eve, mut eve_events, _) = join(&room, "eve", b"wrong key").await;
    let (bob, eve) = tokio::join!(tone_level(&mut bob_events), tone_level(&mut eve_events));
    println!("bob (new key) hears {bob:.3}, eve (wrong key) hears {eve:.3}");
    assert!(bob > 0.1, "someone joining after a key change must hear the others");
    assert!(eve < 0.01, "nobody may hear anything without the key");
    println!("ok");
}
