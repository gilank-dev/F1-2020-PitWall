use f1_2020_pitwall::ai::engineer::instant_tactical_answer;
use f1_2020_pitwall::audio::dsp::{apply_fia_radio_dsp, decode_mp3_to_mono_f32, normalize_f1_en_phonetics};
use f1_2020_pitwall::audio::tts::synthesize_edge_ryan_mp3;
use f1_2020_pitwall::config::FeatureToggles;
use f1_2020_pitwall::telemetry::{RadioEvent, TelemetryEngine};
use f1_2020_pitwall::udp::decode_packet;
use std::collections::HashMap;

fn hdr(pkt_id: u8, session_time: f32, player_idx: u8) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&2020u16.to_le_bytes());
    b.push(1);
    b.push(18);
    b.push(1);
    b.push(pkt_id);
    b.extend_from_slice(&888777666u64.to_le_bytes());
    b.extend_from_slice(&session_time.to_le_bytes());
    b.extend_from_slice(&42u32.to_le_bytes());
    b.push(player_idx);
    b.push(255);
    b
}

fn push_events(map: &mut HashMap<String, String>, evs: Vec<RadioEvent>) {
    for e in evs {
        assert!(!e.message.starts_with("__AI_BRIEFING__"), "Proactive callout leaked AI tag: {}", e.message);
        assert!(!e.message.contains("NaN"), "Invalid NaN in callout: {}", e.message);
        assert!(!e.message.trim().is_empty(), "Empty callout for {}", e.key);
        map.insert(e.key, e.message);
    }
}

#[test]
fn all_zero_token_pitwall_voice_callouts_fire_and_normalize_cleanly() {
    let mut eng = TelemetryEngine::new();
    let mut feats = FeatureToggles::default();
    feats.lap_ai_briefing = true;
    feats.corner_callouts = true;

    let mut emitted: HashMap<String, String> = HashMap::new();

    // 1. Participants (Player=0, Verstappen=1, Hamilton=2, Leclerc teammate=3)
    let mut p4 = hdr(4, 100.0, 0);
    p4.resize(1213, 0);
    p4[24] = 5;
    let set_part = |buf: &mut Vec<u8>, idx: usize, did: u8, tid: u8, name: &[u8]| {
        let off = 25 + idx * 54;
        buf[off + 1] = did;
        buf[off + 2] = tid;
        buf[off + 5..off + 5 + name.len()].copy_from_slice(name);
    };
    set_part(&mut p4, 0, 255, 1, b"LankDev"); // Ferrari
    set_part(&mut p4, 1, 9, 2, b"");          // Verstappen
    set_part(&mut p4, 2, 7, 0, b"");          // Hamilton
    set_part(&mut p4, 3, 58, 1, b"");         // Leclerc (teammate)
    set_part(&mut p4, 4, 54, 8, b"");         // Norris
    eng.ingest_packet(decode_packet(&p4).unwrap(), &feats);

    // 2. Session (Spa 7004m, Race 22 laps, Marshal yellow, Rain in 5m, VSC)
    let mut p1 = hdr(1, 100.1, 0);
    p1.resize(251, 0);
    p1[27] = 22;
    p1[28..30].copy_from_slice(&7004u16.to_le_bytes());
    p1[30] = 10; // Race
    p1[31] = 10; // Spa
    p1[37] = 80;
    p1[42] = 2;
    p1[43..47].copy_from_slice(&0.10f32.to_le_bytes());
    p1[47] = 0;
    p1[48..52].copy_from_slice(&0.30f32.to_le_bytes());
    p1[52] = 3; // Yellow zone
    p1[148] = 0; // Normal SC initially
    p1[149] = 0; // Offline game
    p1[150] = 1; // num_weather_forecast_samples
    p1[151] = 10; // session_type Race
    p1[152] = 5; // time_offset 5 min
    p1[153] = 3; // Light Rain
    let (evs, _) = eng.ingest_packet(decode_packet(&p1).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // 3. CarStatus: Fuel surplus +2.1L Standard mix -> fuel_rich_push
    let mut p7 = hdr(7, 100.2, 0);
    p7.resize(1344, 0);
    for i in 0..5 {
        let off = 24 + i * 60;
        p7[off + 29] = 18; // Medium
        p7[off + 30] = 17;
    }
    p7[24 + 2] = 1; // Standard mix
    p7[24 + 5..24 + 9].copy_from_slice(&35.0f32.to_le_bytes());
    p7[24 + 13..24 + 17].copy_from_slice(&2.1f32.to_le_bytes()); // +2.1L surplus
    p7[24 + 22] = 1; // DRS allowed
    p7[24 + 25..24 + 29].copy_from_slice(&[35, 34, 42, 38]); // wear
    p7[24 + 31] = 8; // tyre age
    eng.ingest_packet(decode_packet(&p7).unwrap(), &feats);

    // 4. LapData Lap 3 -> Lap 4 transition:
    // Positions: P1 Hamilton (car 2), P2 Verstappen (car 1), P3 Player (car 0), P4 Norris (car 4), P5 Leclerc (car 3)
    let write_lap = |buf: &mut Vec<u8>, ci: usize, pos: u8, lap: u8, dist: f32, total_d: f32, pit: u8, pen: u8| {
        let off = 24 + ci * 53;
        buf[off..off + 4].copy_from_slice(&105.0f32.to_le_bytes());
        buf[off + 4..off + 8].copy_from_slice(&40.0f32.to_le_bytes());
        let best_t = 103.5f32 + (pos as f32) * 0.2;
        buf[off + 12..off + 16].copy_from_slice(&best_t.to_le_bytes());
        buf[off + 16..off + 18].copy_from_slice(&24310u16.to_le_bytes());
        buf[off + 19..off + 21].copy_from_slice(&26840u16.to_le_bytes());
        buf[off + 32..off + 36].copy_from_slice(&dist.to_le_bytes());
        buf[off + 36..off + 40].copy_from_slice(&total_d.to_le_bytes());
        buf[off + 44] = pos;
        buf[off + 45] = lap;
        buf[off + 46] = pit;
        buf[off + 49] = pen;
        buf[off + 51] = 1;
        buf[off + 52] = 2;
    };

    let mut p2 = hdr(2, 100.3, 0);
    p2.resize(1190, 0);
    write_lap(&mut p2, 2, 1, 3, 2120.0, 23120.0, 0, 0);
    write_lap(&mut p2, 1, 2, 3, 2075.0, 23075.0, 0, 3); // Verstappen 0.8s ahead w/ 3s pen
    write_lap(&mut p2, 0, 3, 3, 2030.0, 23030.0, 0, 0); // Player P3 (DRS train behind Ham+Ver!)
    write_lap(&mut p2, 4, 4, 3, 1980.0, 22980.0, 0, 0); // Norris 0.9s behind
    write_lap(&mut p2, 3, 5, 3, 1750.0, 22750.0, 0, 0); // Leclerc P5
    let (evs, _) = eng.ingest_packet(decode_packet(&p2).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Wait 1.6s so real wall-clock closing rate sampler measures Norris closing fast behind us
    std::thread::sleep(std::time::Duration::from_millis(1600));

    // Next packet: Norris closing behind, Player closing/DRS on Verstappen, Lap 4 briefing!
    let mut p6 = hdr(6, 102.2, 0);
    p6.resize(1307, 0);
    p6[24..26].copy_from_slice(&275u16.to_le_bytes()); // player 275 km/h
    p6[24 + 18] = 1; // DRS active
    eng.ingest_packet(decode_packet(&p6).unwrap(), &feats);

    let mut p2_next = hdr(2, 102.3, 0);
    p2_next.resize(1190, 0);
    write_lap(&mut p2_next, 2, 1, 4, 2280.0, 23280.0, 0, 0);
    write_lap(&mut p2_next, 1, 2, 4, 2235.0, 23235.0, 0, 3); // Verstappen 0.8s ahead!
    write_lap(&mut p2_next, 0, 3, 4, 2195.0, 23195.0, 0, 0); // Player Lap 4!
    write_lap(&mut p2_next, 4, 4, 4, 2180.0, 23180.0, 0, 0); // Norris closed from 50m -> 15m!
    write_lap(&mut p2_next, 3, 5, 4, 1900.0, 22900.0, 1, 0); // Leclerc pits!
    let (evs, _) = eng.ingest_packet(decode_packet(&p2_next).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Now test rival pit overcut (Verstappen pits!), undercut threat (Norris pits!), and Verstappen pit exit on Soft!
    let mut p2_pit = hdr(2, 104.0, 0);
    p2_pit.resize(1190, 0);
    write_lap(&mut p2_pit, 2, 1, 4, 2480.0, 23480.0, 0, 0);
    write_lap(&mut p2_pit, 1, 2, 4, 2400.0, 23400.0, 1, 3); // Verstappen pits
    write_lap(&mut p2_pit, 0, 3, 4, 2390.0, 23390.0, 0, 0);
    write_lap(&mut p2_pit, 4, 4, 4, 2360.0, 23360.0, 1, 0); // Norris pits -> undercut threat
    write_lap(&mut p2_pit, 3, 5, 4, 2000.0, 23000.0, 0, 0); // Leclerc exits pits
    let (evs, _) = eng.ingest_packet(decode_packet(&p2_pit).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Swap Verstappen to Soft and exit pits just behind us!
    p7[24 + 60 + 29] = 16; // Soft C5
    let (evs, _) = eng.ingest_packet(decode_packet(&p7).unwrap(), &feats);
    push_events(&mut emitted, evs);

    let mut p2_exit = hdr(2, 110.0, 0);
    p2_exit.resize(1190, 0);
    write_lap(&mut p2_exit, 2, 1, 4, 2800.0, 23800.0, 0, 0);
    write_lap(&mut p2_exit, 0, 2, 4, 2760.0, 23760.0, 0, 0); // Player now P2! (~0.6s behind Hamilton P1)
    write_lap(&mut p2_exit, 1, 3, 4, 2640.0, 23640.0, 0, 3); // Verstappen exits pits 1.8s behind us (breaks DRS!)
    write_lap(&mut p2_exit, 4, 4, 4, 2500.0, 23500.0, 0, 0);
    write_lap(&mut p2_exit, 3, 5, 4, 2300.0, 23300.0, 0, 0);
    let (evs, _) = eng.ingest_packet(decode_packet(&p2_exit).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Trigger Yellow Flag while within 1.0s of Hamilton -> overtake_hold_yellow!
    p7[24 + 25..24 + 29].copy_from_slice(&[65, 65, 66, 65]); // high wear -> pit_window_open
    p7[24 + 42] = 3; // Yellow flag first (vehicle_fia_flags at offset +42)
    let (evs, _) = eng.ingest_packet(decode_packet(&p7).unwrap(), &feats);
    push_events(&mut emitted, evs);
    let (evs, _) = eng.ingest_packet(decode_packet(&p2_exit).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Clear Yellow -> Green flag, then test heavy wing damage holding lunge -> overtake_hold_damage!
    p7[24 + 42] = 1; // Green flag clear!
    p7[24 + 36] = 38; // 38% FL front wing damage
    let (evs, _) = eng.ingest_packet(decode_packet(&p7).unwrap(), &feats);
    push_events(&mut emitted, evs);
    let (evs, _) = eng.ingest_packet(decode_packet(&p2_exit).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Check F1 HUD Broadcast & Strategy snapshot fields
    assert!(eng.state.pit_rejoin_track_frac.is_some(), "Expected pit_rejoin_track_frac populated");
    assert!(eng.state.leaderboard.iter().any(|r| r.has_fastest_lap), "Expected FL badge on grid");
    assert_ne!(eng.state.s1_status, "none", "Expected broadcast sector status");

    // Verify all critical immersive & safety-hold events fired!
    for expected in [
        "rain_soon",
        "drs_attack_ahead",
        "ahead_penalty_window",
        "rival_closing_behind",
        "drs_train_alert",
        "drs_broken",
        "lap_brief_4",
        "pit_team_3",
        "rival_pitted_overcut",
        "rival_undercut_threat",
        "pit_exit_1",
        "overtake_hold_yellow",
        "overtake_hold_damage",
        "fuel_rich_push",
        "pit_window_open",
        "flag_yellow",
        "flag_green",
    ] {
        assert!(
            emitted.contains_key(expected),
            "Missing expected voice callout '{expected}'. Emitted keys: {:?}",
            emitted.keys().collect::<Vec<_>>()
        );
    }
    assert!(emitted["overtake_done"].contains("LankDev"), "Expected personalized driver name in overtake encouragement: {}", emitted["overtake_done"]);
    assert!(emitted["lap_brief_4"].contains("LankDev"), "Expected personalized driver name in lap briefing: {}", emitted["lap_brief_4"]);

    // Verify every single emitted voice line normalizes cleanly for Ryan UK speech
    for (k, msg) in &emitted {
        let spoken = normalize_f1_en_phonetics(msg);
        assert!(!spoken.contains('~'), "Unnormalized tilde in {k}: {spoken}");
        assert!(!spoken.contains('%'), "Unnormalized % in {k}: {spoken}");
        assert!(!spoken.contains("km/h"), "Unnormalized km/h in {k}: {spoken}");
        println!("[VOICE CALLOUT OK] {k}: {spoken}");
    }
}

#[test]
fn no_overtake_spam_or_pit_flood_and_siapa_aja_queries() {
    let mut eng = TelemetryEngine::new();
    let feats = FeatureToggles::default();

    // Roster: P0 Player, P1 Verstappen, P2 Hamilton, P3 Leclerc, P4 Norris, P5 Perez, P6 Sainz
    let mut p4 = hdr(4, 200.0, 0);
    p4.resize(1213, 0);
    p4[24] = 7;
    let set_part = |buf: &mut Vec<u8>, idx: usize, did: u8, tid: u8, name: &[u8]| {
        let off = 25 + idx * 54;
        buf[off + 1] = did;
        buf[off + 2] = tid;
        buf[off + 5..off + 5 + name.len()].copy_from_slice(name);
    };
    set_part(&mut p4, 0, 255, 1, b"LankDev");
    set_part(&mut p4, 1, 9, 2, b"");  // Verstappen
    set_part(&mut p4, 2, 7, 0, b"");  // Hamilton
    set_part(&mut p4, 3, 58, 1, b""); // Leclerc
    set_part(&mut p4, 4, 54, 8, b""); // Norris
    set_part(&mut p4, 5, 14, 4, b""); // Perez
    set_part(&mut p4, 6, 0, 8, b"");  // Sainz
    eng.ingest_packet(decode_packet(&p4).unwrap(), &feats);

    let mut p1 = hdr(1, 200.1, 0);
    p1.resize(251, 0);
    p1[27] = 20;
    p1[28..30].copy_from_slice(&5000u16.to_le_bytes());
    p1[30] = 10; // Race
    p1[31] = 10;
    eng.ingest_packet(decode_packet(&p1).unwrap(), &feats);

    let mut p7 = hdr(7, 200.2, 0);
    p7.resize(1344, 0);
    for i in 0..7 {
        let off = 24 + i * 60;
        p7[off + 29] = 18;
        p7[off + 30] = 17;
    }
    p7[24 + 5..24 + 9].copy_from_slice(&35.0f32.to_le_bytes());
    p7[24 + 13..24 + 17].copy_from_slice(&1.2f32.to_le_bytes());
    p7[24 + 22] = 1; // DRS allowed
    eng.ingest_packet(decode_packet(&p7).unwrap(), &feats);

    let mut p6 = hdr(6, 200.3, 0);
    p6.resize(1307, 0);
    p6[24..26].copy_from_slice(&285u16.to_le_bytes());
    eng.ingest_packet(decode_packet(&p6).unwrap(), &feats);

    let write_lap = |buf: &mut Vec<u8>, ci: usize, pos: u8, lap: u8, dist: f32, total_d: f32, pit: u8| {
        let off = 24 + ci * 53;
        buf[off..off + 4].copy_from_slice(&92.0f32.to_le_bytes());
        buf[off + 4..off + 8].copy_from_slice(&40.0f32.to_le_bytes());
        buf[off + 32..off + 36].copy_from_slice(&dist.to_le_bytes());
        buf[off + 36..off + 40].copy_from_slice(&total_d.to_le_bytes());
        buf[off + 44] = pos;
        buf[off + 45] = lap;
        buf[off + 46] = pit;
    };

    // Simulate 25 telemetry ticks stuck behind Verstappen (car 1) with oscillating gap 0.65s..1.4s & DRS toggling
    let mut attack_count = 0usize;
    let mut closing_count = 0usize;
    for tick in 0..25 {
        p7[24 + 22] = if tick % 3 == 0 { 1 } else { 0 };
        eng.ingest_packet(decode_packet(&p7).unwrap(), &feats);

        let mut p2 = hdr(2, 201.0 + tick as f32 * 0.5, 0);
        p2.resize(1190, 0);
        let gap_m = if tick % 2 == 0 { 35.0 } else { 85.0 }; // 0.6s <-> 1.5s
        let base = 10_000.0 + tick as f32 * 120.0;
        write_lap(&mut p2, 1, 1, 3 + (tick / 12) as u8, 2500.0, base + gap_m, 0);
        write_lap(&mut p2, 0, 2, 3 + (tick / 12) as u8, 2500.0, base, 0);
        write_lap(&mut p2, 2, 3, 3 + (tick / 12) as u8, 2400.0, base - 75.0, 0);
        write_lap(&mut p2, 4, 4, 3 + (tick / 12) as u8, 2300.0, base - 250.0, 0);
        write_lap(&mut p2, 5, 5, 3 + (tick / 12) as u8, 2200.0, base - 450.0, 0);
        write_lap(&mut p2, 6, 6, 3 + (tick / 12) as u8, 2100.0, base - 650.0, 0);
        write_lap(&mut p2, 3, 7, 3 + (tick / 12) as u8, 2000.0, base - 850.0, 0);

        let (evs, _) = eng.ingest_packet(decode_packet(&p2).unwrap(), &feats);
        for e in evs {
            if e.key == "drs_attack_ahead" {
                attack_count += 1;
            }
            if e.key == "closing_driver_ahead" {
                closing_count += 1;
            }
        }
    }
    assert_eq!(attack_count, 1, "Overtake callout must fire ONLY ONCE per rival battle, got {attack_count}");
    assert_eq!(closing_count, 0, "Should not downgrade-spam closing after overtake attack was already advised");

    // Check empty pit lane Q&A
    let empty_pit_ans = instant_tactical_answer("ada siapa aja yang di pit?", &eng.state).unwrap();
    assert!(empty_pit_ans.to_lowercase().contains("clear") || empty_pit_ans.to_lowercase().contains("no drivers"), "Unexpected empty pit reply: {empty_pit_ans}");

    // Simulate 4 cars diving into the pits simultaneously (Hamilton, Norris, Perez, Sainz)
    let mut p2_pit_rush = hdr(2, 220.0, 0);
    p2_pit_rush.resize(1190, 0);
    write_lap(&mut p2_pit_rush, 1, 1, 5, 3200.0, 21_500.0, 0);
    write_lap(&mut p2_pit_rush, 0, 2, 5, 3150.0, 21_450.0, 0);
    write_lap(&mut p2_pit_rush, 2, 3, 5, 3050.0, 21_350.0, 1); // Hamilton boxes
    write_lap(&mut p2_pit_rush, 4, 4, 5, 2900.0, 21_200.0, 1); // Norris boxes
    write_lap(&mut p2_pit_rush, 5, 5, 5, 2750.0, 21_050.0, 1); // Perez boxes
    write_lap(&mut p2_pit_rush, 6, 6, 5, 2600.0, 20_900.0, 1); // Sainz boxes
    write_lap(&mut p2_pit_rush, 3, 7, 5, 2400.0, 20_700.0, 0);
    let (evs_pit, _) = eng.ingest_packet(decode_packet(&p2_pit_rush).unwrap(), &feats);
    let pit_chatter_count = evs_pit.iter().filter(|e| e.key.starts_with("pit_")).count();
    assert!(
        pit_chatter_count <= 2,
        "4 simultaneous pit entries should be throttled (got {pit_chatter_count}): {:?}",
        evs_pit.iter().map(|e| &e.key).collect::<Vec<_>>()
    );

    // Check "ada siapa aja yang di pit?" & "ada siapa aja di depan belakang?"
    let pit_names_ans = instant_tactical_answer("siapa saja yang lagi di pit?", &eng.state).unwrap();
    assert!(pit_names_ans.contains("Hamilton") && pit_names_ans.contains("Norris"), "Expected driver names in pit reply: {pit_names_ans}");

    let around_ans = instant_tactical_answer("ada siapa aja di sekitar?", &eng.state).unwrap();
    assert!(around_ans.contains("Verstappen") && around_ans.contains("Hamilton"), "Expected nearby rival names in around-me reply: {around_ans}");
}

#[tokio::test]
async fn live_ryan_uk_tts_synthesizes_and_masters_key_f1_callouts() {
    let samples = [
        "Green light to attack Max Verstappen, LankDev! Fresh grip advantage over his tyres, DRS enabled!",
        "Hold position LankDev, yellow flags ahead! Do not overtake Lewis Hamilton until green track.",
        "Mega move on Lewis Hamilton, LankDev! Up to P2, into the podium places, keep pushing!",
        "Pit window is open! Box this lap for Medium tyres, Rejoin around P4.",
        "Turn 1 left, brake in 95 metres, gear 3, apex 112.",
    ];
    for phrase in samples {
        let spoken = normalize_f1_en_phonetics(phrase);
        match synthesize_edge_ryan_mp3(&spoken, 6, -2).await {
            Ok(mp3) => {
                assert!(mp3.len() > 1500, "MP3 too small for '{spoken}'");
                let (pcm, sr) = decode_mp3_to_mono_f32(&mp3).expect("decode Ryan MP3");
                let radio = apply_fia_radio_dsp(&pcm, sr as f32, true);
                assert!(radio.len() > 8000, "Decoded PCM too short for '{spoken}'");
                println!("[RYAN UK LIVE OK] {} bytes MP3 -> {} PCM samples @ {} Hz: {}", mp3.len(), radio.len(), sr, spoken);
            }
            Err(e) => {
                panic!("Edge Ryan UK synthesis failed for '{spoken}': {e}");
            }
        }
    }
}

#[test]
fn all_positions_quali_ers_and_telemetry_callouts_fire_cleanly() {
    let mut eng = TelemetryEngine::new();
    let feats = FeatureToggles::default();
    assert!(feats.position_race_updates, "All-position updates should be enabled by default");
    let mut emitted: HashMap<String, String> = HashMap::new();

    // Roster setup
    let mut p4 = hdr(4, 300.0, 0);
    p4.resize(1213, 0);
    p4[24] = 18;
    let set_part = |buf: &mut Vec<u8>, idx: usize, did: u8, tid: u8, name: &[u8]| {
        let off = 25 + idx * 54;
        buf[off + 1] = did;
        buf[off + 2] = tid;
        buf[off + 5..off + 5 + name.len()].copy_from_slice(name);
    };
    set_part(&mut p4, 0, 255, 1, b"LankDev");
    set_part(&mut p4, 1, 9, 2, b"");  // Verstappen
    set_part(&mut p4, 2, 7, 0, b"");  // Hamilton
    set_part(&mut p4, 3, 58, 1, b""); // Leclerc
    eng.ingest_packet(decode_packet(&p4).unwrap(), &feats);

    // Part A: Qualifying Session (Q3 @ Monza, 118s left, OutLap -> Final Corner Arm -> Purple S2 -> Speed Trap)
    let mut p1_q = hdr(1, 301.0, 0);
    p1_q.resize(251, 0);
    p1_q[27] = 0;
    p1_q[28..30].copy_from_slice(&5793u16.to_le_bytes());
    p1_q[30] = 7; // Q3
    p1_q[31] = 11; // Monza
    p1_q[33..35].copy_from_slice(&118u16.to_le_bytes()); // session_time_left @ offset 33 = 118s
    let (evs, _) = eng.ingest_packet(decode_packet(&p1_q).unwrap(), &feats);
    push_events(&mut emitted, evs);

    let write_lap_q = |buf: &mut Vec<u8>, ci: usize, pos: u8, lap: u8, dist: f32, total_d: f32, s1: u16, s2: u16, os2: u16, grid: u8, dstat: u8| {
        let off = 24 + ci * 53;
        buf[off..off + 4].copy_from_slice(&81.5f32.to_le_bytes());
        buf[off + 4..off + 8].copy_from_slice(&52.0f32.to_le_bytes());
        buf[off + 8..off + 10].copy_from_slice(&s1.to_le_bytes());
        buf[off + 10..off + 12].copy_from_slice(&s2.to_le_bytes());
        buf[off + 12..off + 16].copy_from_slice(&80.8f32.to_le_bytes());
        buf[off + 26..off + 28].copy_from_slice(&os2.to_le_bytes()); // best_overall_s2_ms @ offset 26
        buf[off + 32..off + 36].copy_from_slice(&dist.to_le_bytes());
        buf[off + 36..off + 40].copy_from_slice(&total_d.to_le_bytes());
        buf[off + 44] = pos;
        buf[off + 45] = lap;
        buf[off + 50] = grid;
        buf[off + 51] = dstat;
        buf[off + 52] = 2;
    };

    // Out-lap released -> approaching final corner (5100 / 5793 >= 0.84)
    let mut p2_q = hdr(2, 302.0, 0);
    p2_q.resize(1190, 0);
    write_lap_q(&mut p2_q, 1, 1, 2, 1200.0, 7000.0, 26000, 25000, 25000, 0, 1);
    write_lap_q(&mut p2_q, 0, 4, 1, 900.0, 900.0, 0, 0, 25000, 0, 3); // Out Lap!
    let (evs, _) = eng.ingest_packet(decode_packet(&p2_q).unwrap(), &feats);
    push_events(&mut emitted, evs);

    write_lap_q(&mut p2_q, 0, 4, 1, 5150.0, 5150.0, 0, 0, 25000, 0, 3); // >= 84% Out Lap -> final corner arm!
    let (evs, _) = eng.ingest_packet(decode_packet(&p2_q).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Purple S2 on flying lap + In-Lap cooldown + Player speed trap + Checkered Flag Q
    write_lap_q(&mut p2_q, 0, 2, 2, 4200.0, 10000.0, 25800, 24900, 24900, 0, 1); // Purple S2!
    let (evs, _) = eng.ingest_packet(decode_packet(&p2_q).unwrap(), &feats);
    push_events(&mut emitted, evs);

    write_lap_q(&mut p2_q, 0, 2, 2, 4500.0, 10300.0, 25800, 24900, 24900, 0, 2); // In Lap!
    let (evs, _) = eng.ingest_packet(decode_packet(&p2_q).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Speed trap event by player (348 km/h)
    let mut p3_sptp = hdr(3, 305.0, 0);
    p3_sptp.extend_from_slice(b"SPTP");
    p3_sptp.push(0);
    p3_sptp.extend_from_slice(&348.0f32.to_le_bytes());
    p3_sptp.extend_from_slice(&[0u8; 2]);
    let (evs, _) = eng.ingest_packet(decode_packet(&p3_sptp).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Part B: New Race Session (new sessionUID) -> test P17 recovery, P10 bubble, P11, P3, P2, P1, Halfway, 5L, Checkered Flag P1, ERS, Engine Hot
    let hdr_race = |pid: u8, st: f32| -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&2020u16.to_le_bytes());
        b.push(1);
        b.push(18);
        b.push(1);
        b.push(pid);
        b.extend_from_slice(&999888777u64.to_le_bytes());
        b.extend_from_slice(&st.to_le_bytes());
        b.extend_from_slice(&99u32.to_le_bytes());
        b.push(0);
        b.push(255);
        b
    };

    let mut p1_r = hdr_race(1, 10.0);
    p1_r.resize(251, 0);
    p1_r[27] = 10; // 10-lap race
    p1_r[28..30].copy_from_slice(&5793u16.to_le_bytes());
    p1_r[30] = 10; // Race
    p1_r[31] = 11;
    p1_r[42] = 0;
    eng.ingest_packet(decode_packet(&p1_r).unwrap(), &feats);

    // Lights Out LGOT
    let mut p3_lgot = hdr_race(3, 10.5);
    p3_lgot.extend_from_slice(b"LGOT");
    p3_lgot.extend_from_slice(&[0u8; 7]);
    let (evs, _) = eng.ingest_packet(decode_packet(&p3_lgot).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Telemetry + Status triggering engine temp, ERS 95% None deploy, then ERS 8% Hotlap
    let mut p6_r = hdr_race(6, 11.0);
    p6_r.resize(1307, 0);
    p6_r[24..26].copy_from_slice(&240u16.to_le_bytes()); // 240 km/h
    p6_r[24 + 36..24 + 38].copy_from_slice(&125u16.to_le_bytes()); // engine temp 125C!
    let (evs, _) = eng.ingest_packet(decode_packet(&p6_r).unwrap(), &feats);
    push_events(&mut emitted, evs);

    let mut p7_r = hdr_race(7, 11.1);
    p7_r.resize(1344, 0);
    p7_r[24 + 29] = 16; // Soft
    p7_r[24 + 5..24 + 9].copy_from_slice(&12.0f32.to_le_bytes());
    p7_r[24 + 13..24 + 17].copy_from_slice(&(-1.5f32).to_le_bytes()); // -1.5L critical fuel deficit
    p7_r[24 + 40] = 72; // 72% engine damage
    p7_r[24 + 41] = 74; // 74% gearbox damage
    p7_r[24 + 42] = 0;
    p7_r[24 + 43..24 + 47].copy_from_slice(&3_840_000.0f32.to_le_bytes()); // wait check offset: 42+1..46? No: in decoder 417 vehicle_fia_flags, 418 ers_store_energy!
    // Use exact CarStatus offsets:
    // 0:tc, 1:abs, 2:mix, 3:bb, 4:pitLim, 5..9:fuel, 9..13:cap, 13..17:remLaps, 17..19:maxRpm, 19..21:idleRpm,
    // 21:maxG, 22:drsA, 23..25:drsDist, 25..29:wear, 29:act, 30:vis, 31:age, 32..36:dmg,
    // 36:flw, 37:frw, 38:rw, 39:drsf, 40:engD, 41:gbxD, 42:flag, 43..47:ersStore, 47:ersMode
    p7_r[24 + 43..24 + 47].copy_from_slice(&3_840_000.0f32.to_le_bytes()); // 96% ERS!
    p7_r[24 + 47] = 0; // None deploy mode -> triggers ers_full_deploy!
    let (evs, _) = eng.ingest_packet(decode_packet(&p7_r).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Trigger every position band: P17 -> P11 -> P10 -> P2 -> P1 controlling + Halfway (Lap 6 of 10) + 5-to-go (Lap 5)
    let mut set_race_grid = |st: f32, p_pos: u8, lap: u8, dist: f32, p_tot: f32, ahead_ci: usize, ahead_tot: f32, behind_ci: usize, behind_tot: f32| {
        let mut p2 = hdr_race(2, st);
        p2.resize(1190, 0);
        let fill = |buf: &mut Vec<u8>, ci: usize, pos: u8, tot: f32, grid: u8| {
            let off = 24 + ci * 53;
            buf[off..off + 4].copy_from_slice(&82.0f32.to_le_bytes());
            buf[off + 4..off + 8].copy_from_slice(&30.0f32.to_le_bytes());
            buf[off + 32..off + 36].copy_from_slice(&dist.to_le_bytes());
            buf[off + 36..off + 40].copy_from_slice(&tot.to_le_bytes());
            buf[off + 44] = pos;
            buf[off + 45] = lap;
            buf[off + 50] = grid;
            buf[off + 51] = 1;
            buf[off + 52] = 2;
        };
        fill(&mut p2, 0, p_pos, p_tot, 18); // Started P18!
        if p_pos > 1 {
            fill(&mut p2, ahead_ci, p_pos - 1, ahead_tot, 1);
        }
        fill(&mut p2, behind_ci, p_pos + 1, behind_tot, 3);
        let (evs, _) = eng.ingest_packet(decode_packet(&p2).unwrap(), &feats);
        push_events(&mut emitted, evs);
    };

    // Lap 1 settle (>55% dist)
    set_race_grid(25.0, 17, 1, 3500.0, 3500.0, 1, 3700.0, 2, 3420.0);
    // Lap 2 in P17 recovery
    set_race_grid(45.0, 17, 2, 1200.0, 7000.0, 1, 7250.0, 2, 6920.0);
    // Lap 3 in P11 knocking on Top 10 (~1.8s behind P10)
    set_race_grid(65.0, 11, 3, 1800.0, 13400.0, 1, 13500.0, 2, 13300.0);
    // Lap 4 in P10 bubble (~1.3s ahead of P11)
    set_race_grid(85.0, 10, 4, 2100.0, 19500.0, 1, 19700.0, 2, 19430.0);
    // Lap 5 (= 5 laps remaining in 10-lap race!) in P2 chasing P1 (~1.4s behind P1) + Grid Climb +16 places milestone!
    set_race_grid(105.0, 2, 5, 2200.0, 25400.0, 1, 25480.0, 2, 25200.0);
    // Lap 6 (= Half distance 10/2 + 1 = 6) in P1 leading by > 4s
    set_race_grid(125.0, 1, 6, 2300.0, 31500.0, 1, 31500.0, 2, 31200.0);

    // Checkered Flag in P1
    let mut p3_chqf = hdr_race(3, 210.0);
    p3_chqf.extend_from_slice(b"CHQF");
    p3_chqf.extend_from_slice(&[0u8; 7]);
    let (evs, _) = eng.ingest_packet(decode_packet(&p3_chqf).unwrap(), &feats);
    push_events(&mut emitted, evs);

    for expected in [
        "session_briefing",
        "quali_countdown_2m",
        "quali_outlap_released",
        "quali_final_corner_arm",
        "purple_s2_live",
        "inlap_cooldown",
        "speed_trap_record",
        "race_start_push",
        "engine_hot",
        "fuel_crit",
        "pu_wear_warn",
        "gbx_wear_warn",
        "ers_full_deploy",
        "lap1_settle",
        "pos_recovery_push",
        "pos_p11_points_knock",
        "pos_p10_bubble",
        "five_laps_left",
        "pos_p2_hunt_lead",
        "grid_gain_milestone",
        "half_distance",
        "pos_p1_control",
        "chqf",
    ] {
        assert!(
            emitted.contains_key(expected),
            "Missing expected auto-audio callout '{expected}'. Emitted: {:?}",
            emitted.keys().collect::<Vec<_>>()
        );
    }

    // Check every emitted line is clean Ryan UK speech with zero symbols
    for (k, msg) in &emitted {
        let spoken = normalize_f1_en_phonetics(msg);
        assert!(!spoken.contains('~'), "Tilde in {k}: {spoken}");
        assert!(!spoken.contains('%'), "Percent symbol in {k}: {spoken}");
        assert!(!spoken.contains("km/h"), "Raw km/h in {k}: {spoken}");
        println!("[FULL CALLOUT OK] {k}: {spoken}");
    }
}

#[test]
fn mercedes_style_tyre_swaps_pit_lane_pos_changes_fastest_lap_and_frustration_work() {
    let mut eng = TelemetryEngine::new();
    let feats = FeatureToggles::default();
    let mut emitted: HashMap<String, String> = HashMap::new();

    let mut p4 = hdr(4, 400.0, 0);
    p4.resize(1213, 0);
    p4[24] = 5;
    let set_part = |buf: &mut Vec<u8>, idx: usize, did: u8, tid: u8, name: &[u8]| {
        let off = 25 + idx * 54;
        buf[off + 1] = did;
        buf[off + 2] = tid;
        buf[off + 5..off + 5 + name.len()].copy_from_slice(name);
    };
    set_part(&mut p4, 0, 255, 0, b"LankDev");
    set_part(&mut p4, 1, 9, 2, b"");  // Verstappen
    set_part(&mut p4, 2, 7, 0, b"");  // Hamilton
    set_part(&mut p4, 3, 58, 1, b""); // Leclerc
    set_part(&mut p4, 4, 54, 8, b""); // Norris
    eng.ingest_packet(decode_packet(&p4).unwrap(), &feats);

    let mut p1 = hdr(1, 400.1, 0);
    p1.resize(251, 0);
    p1[27] = 15;
    p1[28..30].copy_from_slice(&5000u16.to_le_bytes());
    p1[30] = 10;
    p1[31] = 10;
    eng.ingest_packet(decode_packet(&p1).unwrap(), &feats);

    let mut p7 = hdr(7, 400.2, 0);
    p7.resize(1344, 0);
    for i in 0..5 {
        let off = 24 + i * 60;
        p7[off + 29] = 18; // Medium
        p7[off + 30] = 17;
    }
    eng.ingest_packet(decode_packet(&p7).unwrap(), &feats);

    let write_lap = |buf: &mut Vec<u8>, ci: usize, pos: u8, lap: u8, dist: f32, total_d: f32, pit: u8| {
        let off = 24 + ci * 53;
        buf[off..off + 4].copy_from_slice(&88.0f32.to_le_bytes());
        buf[off + 4..off + 8].copy_from_slice(&35.0f32.to_le_bytes());
        buf[off + 32..off + 36].copy_from_slice(&dist.to_le_bytes());
        buf[off + 36..off + 40].copy_from_slice(&total_d.to_le_bytes());
        buf[off + 44] = pos;
        buf[off + 45] = lap;
        buf[off + 46] = pit;
        buf[off + 51] = 1;
        buf[off + 52] = 2;
    };

    // Baseline Lap 2: P1 Verstappen, P2 Hamilton, P3 Leclerc, P4 Player, P5 Norris
    let mut p2 = hdr(2, 401.0, 0);
    p2.resize(1190, 0);
    write_lap(&mut p2, 1, 1, 2, 2400.0, 7400.0, 0);
    write_lap(&mut p2, 2, 2, 2, 2350.0, 7350.0, 0);
    write_lap(&mut p2, 3, 3, 2, 2300.0, 7300.0, 0);
    write_lap(&mut p2, 0, 4, 2, 2200.0, 7200.0, 0);
    write_lap(&mut p2, 4, 5, 2, 2100.0, 7100.0, 0);
    eng.ingest_packet(decode_packet(&p2).unwrap(), &feats);

    // On-track position change: Hamilton passes Verstappen for P1!
    write_lap(&mut p2, 2, 1, 2, 2700.0, 7700.0, 0);
    write_lap(&mut p2, 1, 2, 2, 2680.0, 7680.0, 0);
    write_lap(&mut p2, 3, 3, 2, 2600.0, 7600.0, 0);
    write_lap(&mut p2, 0, 4, 2, 2500.0, 7500.0, 0);
    write_lap(&mut p2, 4, 5, 2, 2400.0, 7400.0, 0);
    let (evs, _) = eng.ingest_packet(decode_packet(&p2).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Two cars ahead box at once (Hamilton + Verstappen) + Verstappen switches to Hard tyres!
    write_lap(&mut p2, 2, 1, 2, 2900.0, 7900.0, 1);
    write_lap(&mut p2, 1, 2, 2, 2880.0, 7880.0, 1);
    let (evs, _) = eng.ingest_packet(decode_packet(&p2).unwrap(), &feats);
    push_events(&mut emitted, evs);

    p7[24 + 60 + 29] = 19; // Hard C2 for Verstappen
    p7[24 + 60 + 30] = 18;
    let (evs, _) = eng.ingest_packet(decode_packet(&p7).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Player enters pit, switches to Hard, exits pit
    write_lap(&mut p2, 0, 4, 3, 100.0, 10100.0, 1);
    let (evs, _) = eng.ingest_packet(decode_packet(&p2).unwrap(), &feats);
    push_events(&mut emitted, evs);
    p7[24 + 29] = 19; // Player Hard
    eng.ingest_packet(decode_packet(&p7).unwrap(), &feats);
    write_lap(&mut p2, 0, 4, 3, 350.0, 10350.0, 0);
    let (evs, _) = eng.ingest_packet(decode_packet(&p2).unwrap(), &feats);
    push_events(&mut emitted, evs);

    // Player sets Fastest Lap of the race (FTLP)
    let mut p3_fl = hdr(3, 450.0, 0);
    p3_fl.extend_from_slice(b"FTLP");
    p3_fl.push(0);
    p3_fl.extend_from_slice(&84.321f32.to_le_bytes());
    p3_fl.extend_from_slice(&[0u8; 2]);
    let (evs, _) = eng.ingest_packet(decode_packet(&p3_fl).unwrap(), &feats);
    push_events(&mut emitted, evs);

    for expected in ["field_pos_change", "cars_ahead_pitting", "rival_tyre_swap", "pit_enter", "pit_exit_player", "ftlp"] {
        assert!(
            emitted.contains_key(expected),
            "Missing expected event '{expected}'. Emitted: {:?}",
            emitted.keys().collect::<Vec<_>>()
        );
    }
    assert!(emitted["rival_tyre_swap"].contains("Hard"), "Expected compound in tyre swap callout: {}", emitted["rival_tyre_swap"]);
    assert!(emitted["ftlp"].contains("fastest lap of anyone"), "Expected Mercedes-style FL appreciation: {}", emitted["ftlp"]);

    // Frustrated driver zero-token Q&A check
    let calm = instant_tactical_answer("parah banget sih sial", &eng.state).unwrap();
    assert!(
        calm.contains("stay in the zone")
            || calm.contains("after the flag")
            || calm.contains("head cool")
            || calm.contains("Deep breath"),
        "Unexpected frustration reply: {calm}"
    );

    // Casual Indonesian full driver info, car health, & G-force Q&A checks
    let drv_full = instant_tactical_answer("info lengkap hamilton", &eng.state).unwrap();
    assert!(drv_full.contains("Hamilton") && drv_full.contains("tyres"), "Unexpected driver detail: {drv_full}");

    let car_hp = instant_tactical_answer("aman ga mobil?", &eng.state).unwrap();
    assert!(car_hp.contains("wing") && car_hp.contains("gearbox"), "Unexpected car health reply: {car_hp}");

    let gf = instant_tactical_answer("g force sekarang", &eng.state).unwrap();
    assert!(gf.contains("lateral") && gf.contains("longitudinal"), "Unexpected g-force reply: {gf}");

    // Minor front wing chip sensitivity (>= 3%)
    p7[24 + 36] = 4; // 4% FL wing damage
    let (evs_wing, _) = eng.ingest_packet(decode_packet(&p7).unwrap(), &feats);
    assert!(
        evs_wing.iter().any(|e| e.key == "wing_dmg_chip"),
        "Expected sensitive wing_dmg_chip alert on 4% damage: {:?}",
        evs_wing
    );
}

#[test]
fn expanded_radio_categories_shuffle_bag_and_priority_tiers() {
    use f1_2020_pitwall::udp::packets::*;
    use f1_2020_pitwall::udp::Packet;

    let mut eng = TelemetryEngine::new();
    let feats = FeatureToggles::default();
    let mut emitted: HashMap<String, (u8, String)> = HashMap::new();
    let collect = |map: &mut HashMap<String, (u8, String)>, evs: Vec<RadioEvent>| {
        for e in evs {
            map.insert(e.key, (e.priority, e.message));
        }
    };

    let mk_hdr = |id: u8, t: f32| PacketHeader {
        packet_format: 2020,
        game_major_version: 1,
        game_minor_version: 18,
        packet_version: 1,
        packet_id: id,
        session_uid: 55443322,
        session_time: t,
        frame_identifier: (t * 20.0) as u32,
        player_car_index: 0,
        secondary_player_car_index: 255,
    };

    // Session Race + Light Rain -> Heavy Rain + VSC -> Green
    let mut sess = PacketSessionData {
        header: mk_hdr(1, 50.0),
        weather: 0,
        track_temperature: 30,
        air_temperature: 24,
        total_laps: 25,
        track_length: 5000,
        session_type: 10, // Race
        track_id: 11,
        formula: 0,
        session_time_left: 2400,
        session_duration: 2400,
        pit_speed_limit: 80,
        game_paused: 0,
        is_spectating: 0,
        spectator_car_index: 0,
        sli_pro_native_support: 0,
        num_marshal_zones: 0,
        marshal_zones: vec![],
        safety_car_status: 2, // VSC
        network_game: 0,
        num_weather_forecast_samples: 0,
        weather_forecast_samples: vec![],
    };
    eng.ingest_packet(Packet::Session(sess.clone()), &feats);

    // Lap 4 on track
    let mut laps = vec![LapData::default(); 22];
    laps[0].car_position = 3;
    laps[0].current_lap_num = 4;
    laps[0].lap_distance = 1200.0;
    laps[0].driver_status = 1;
    laps[0].result_status = 2;
    laps[1].car_position = 2;
    laps[1].current_lap_num = 4;
    laps[1].lap_distance = 1280.0;
    laps[1].result_status = 2;
    eng.ingest_packet(Packet::LapData(PacketLapData { header: mk_hdr(2, 50.1), lap_data: laps.clone() }), &feats);

    // Rain starts (Light Rain = 3)
    sess.weather = 3;
    sess.safety_car_status = 0; // VSC ending!
    sess.header = mk_hdr(1, 55.0);
    let (evs, _) = eng.ingest_packet(Packet::Session(sess.clone()), &feats);
    collect(&mut emitted, evs);

    // Heavy Rain = 4
    sess.weather = 4;
    sess.header = mk_hdr(1, 60.0);
    let (evs, _) = eng.ingest_packet(Packet::Session(sess), &feats);
    collect(&mut emitted, evs);

    // High tyre pressure warning + Heavy Impact (Tier 0)
    let mut ct = vec![CarTelemetryData::default(); 22];
    ct[0].speed = 260;
    ct[0].tyres_pressure = [23.0, 23.0, 25.6, 23.2];
    let (evs, _) = eng.ingest_packet(Packet::CarTelemetry(PacketCarTelemetryData {
        header: mk_hdr(6, 65.0),
        car_telemetry_data: ct.clone(),
        button_status: 0,
        mfd_panel_index: 0,
        mfd_panel_index_secondary: 0,
        suggested_gear: 7,
    }), &feats);
    collect(&mut emitted, evs);

    let mut cm = vec![CarMotionData::default(); 22];
    cm[0].world_forward_dir_z = 32767;
    cm[0].world_right_dir_x = 32767;
    eng.ingest_packet(Packet::Motion(PacketMotionData {
        header: mk_hdr(0, 65.05),
        car_motion_data: cm.clone(),
        suspension_position: [0.0; 4],
        suspension_velocity: [0.0; 4],
        suspension_acceleration: [0.0; 4],
        wheel_speed: [70.0; 4],
        wheel_slip: [0.0; 4],
        local_velocity: [0.0; 3],
        angular_velocity: [0.0; 3],
        angular_acceleration: [0.0; 3],
        front_wheels_angle: 0.0,
    }), &feats);

    // Impact: speed drops 260 -> 90 with 5.4G longitudinal
    ct[0].speed = 90;
    eng.ingest_packet(Packet::CarTelemetry(PacketCarTelemetryData {
        header: mk_hdr(6, 65.2),
        car_telemetry_data: ct,
        button_status: 0,
        mfd_panel_index: 0,
        mfd_panel_index_secondary: 0,
        suggested_gear: 3,
    }), &feats);
    cm[0].g_force_longitudinal = -5.4;
    let (evs, _) = eng.ingest_packet(Packet::Motion(PacketMotionData {
        header: mk_hdr(0, 65.25),
        car_motion_data: cm,
        suspension_position: [0.0; 4],
        suspension_velocity: [0.0; 4],
        suspension_acceleration: [0.0; 4],
        wheel_speed: [25.0; 4],
        wheel_slip: [0.0; 4],
        local_velocity: [0.0; 3],
        angular_velocity: [0.0; 3],
        angular_acceleration: [0.0; 3],
        front_wheels_angle: 0.0,
    }), &feats);
    collect(&mut emitted, evs);

    // Black & white flag (2nd track limits warning in Race)
    laps[0].current_lap_invalid = 1;
    eng.ingest_packet(Packet::LapData(PacketLapData { header: mk_hdr(2, 70.0), lap_data: laps.clone() }), &feats);
    laps[0].current_lap_invalid = 0;
    eng.ingest_packet(Packet::LapData(PacketLapData { header: mk_hdr(2, 71.0), lap_data: laps.clone() }), &feats);
    laps[0].current_lap_invalid = 1;
    let (evs, _) = eng.ingest_packet(Packet::LapData(PacketLapData { header: mk_hdr(2, 72.0), lap_data: laps }), &feats);
    collect(&mut emitted, evs);

    assert_eq!(emitted.get("heavy_impact").map(|x| x.0), Some(0), "heavy_impact must be Tier 0 interrupt");
    assert_eq!(emitted.get("vsc_ending_alert").map(|x| x.0), Some(1));
    assert_eq!(emitted.get("rain_intensifying").map(|x| x.0), Some(1));
    assert_eq!(emitted.get("black_and_white_flag").map(|x| x.0), Some(1));
    assert!(emitted.contains_key("rain_started_drops"));
    assert!(emitted.contains_key("tyre_pressure_warning"));

    // Expanded PTT variations (mantap + radio check + confirm)
    let hype = instant_tactical_answer("mantap", &eng.state).unwrap();
    assert!(!hype.is_empty());
    let conf = instant_tactical_answer("siap", &eng.state).unwrap();
    assert!(!conf.is_empty());
}
