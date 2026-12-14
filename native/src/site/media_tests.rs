//! Deterministic snapshot-only media cases. No audio device or page required.
use super::*;

#[test]
fn site_media_flags_only_record_a_deliberate_normal_progress_point() {
    let fields = serde_json::json!({"playing":true,"selected_playing":false,"media_count":2,
        "media_index":2,"caption_count":2,"caption_index":1,"media_ready":true,
        "media_duration":300,"media_position":81,"volume":40,"rate":125,"pip":false});
    let mut state = Live::default();
    state.update_media(&fields);
    assert!(state.active && !state.player.playing);
    assert_eq!(state.media.subtitle, Some(1));
    let digest = media::key("https://example.test/watch?v=2");
    let mark = state.player.mark(digest).unwrap();
    assert!(mark.valid() && mark.index == 2 && mark.position == 81);
    assert_ne!(mark.key, media::key("https://example.test/watch?v=3"));
    assert_eq!(media::clock(mark.position), "1:21");
    assert_eq!(media::clock(3632), "1:00:32");
    let mut protected = fields;
    protected["protected_media"] = Value::Bool(true);
    state.update_media(&protected);
    assert!(state.player.mark(digest).is_err());
    let old: Playback = serde_json::from_str(r#"{"volume":75,"rate":100}"#).unwrap();
    assert_eq!(old.subtitle, None);
}
