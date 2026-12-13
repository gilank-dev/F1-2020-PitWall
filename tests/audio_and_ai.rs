use f1_2020_pitwall::ai::engineer::{instant_tactical_answer, AIEngineer};
use f1_2020_pitwall::audio::devices::enumerate_devices;
use f1_2020_pitwall::audio::dsp::{
    apply_fia_radio_dsp, apply_highpass_85hz, apply_preamp_and_normalize, linear_resample_mono,
    normalize_f1_en_phonetics, pcm_f32_to_wav_bytes, rms_dbfs, synthesize_fia_chirp,
};
use f1_2020_pitwall::audio::stt::post_correct_f1_transcript;
use f1_2020_pitwall::audio::tts::generate_sec_ms_gec_v2;
use f1_2020_pitwall::config::FeatureToggles;
use f1_2020_pitwall::telemetry::corners::CornerLearner;
use f1_2020_pitwall::telemetry::TelemetryEngine;
use f1_2020_pitwall::udp::decode_packet;

fn write_hdr(buf: &mut Vec<u8>, pkt_id: u8, player_idx: u8, session_time: f32) {
    buf.extend_from_slice(&2020u16.to_le_bytes());
    buf.push(1);
    buf.push(18);
    buf.push(1);
    buf.push(pkt_id);
    buf.extend_from_slice(&1122334455u64.to_le_bytes());
    buf.extend_from_slice(&session_time.to_le_bytes());
    buf.extend_from_slice(&100u32.to_le_bytes());
    buf.push(player_idx);
    buf.push(255);
}

#[test]
fn edge_tts_sec_ms_gec_v2_matches_python_reference() {
    assert_eq!(
        generate_sec_ms_gec_v2(Some(1_700_000_000.0)),
        "2CD23A2CA0B2595A-F3C846C370E05F9CC83ACC5F995C5F5D87A4D0F14CE8936A0F902E64099E38A2"
    );
    assert_eq!(
        generate_sec_ms_gec_v2(Some(1_765_500_000.0)),
        "DBE532B022E6E31D-8606767F2A266492EF26583C68B7088D08CBE3B2D1FAEC1E4C0F68B771D0A595"
    );
}

#[test]
fn audio_dsp_chirps_phonetics_and_device_enumeration_work() {
    let devs = enumerate_devices();
    // Should enumerate cleanly on Windows without panicking
    println!(
        "Audio inputs={}, outputs={}",
        devs.inputs.len(),
        devs.outputs.len()
    );

    // Synthesize 440Hz tone, HPF, preamp, resample, FIA EQ, and WAV encode
    let mut tone: Vec<f32> = (0..16_000)
        .map(|i| 0.04 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16_000.0).sin())
        .collect();
    apply_highpass_85hz(&mut tone, 16_000.0);
    apply_preamp_and_normalize(&mut tone, 9.0);
    let db = rms_dbfs(&tone);
    assert!(db > -30.0 && db <= 0.0, "unexpected rms dbfs: {db}");

    let resampled = linear_resample_mono(&tone, 16_000, 48_000);
    assert!((resampled.len() as i32 - 48_000).abs() <= 4);

    let radio = apply_fia_radio_dsp(&tone, 16_000.0, true);
    assert_eq!(radio.len(), tone.len());
    assert!(radio.iter().all(|s| s.is_finite() && s.abs() <= 1.0));

    let open_c = synthesize_fia_chirp(true, 22_050);
    let close_c = synthesize_fia_chirp(false, 22_050);
    assert!(open_c.len() > 800 && close_c.len() > 800);

    let wav = pcm_f32_to_wav_bytes(&tone, 16_000).expect("wav encode");
    assert!(wav.starts_with(b"RIFF") && wav.len() > 32_000);

    let norm = normalize_f1_en_phonetics("Verstappen +3.2s, speed 298 km/h, wear 45%, 104C");
    assert!(norm.contains("plus 3.2 seconds"));
    assert!(norm.contains("kilometres per hour"));
    assert!(norm.contains("45 percent"));
    assert!(norm.contains("104 degrees"));

    let stt_fix = post_correct_f1_transcript("cek ban ferstapen de er es");
    assert!(stt_fix.contains("Verstappen"));
    assert!(stt_fix.contains("DRS"));
}

#[test]
fn corner_learner_detects_turns_and_learns_braking_gear() {
    let mut cl = CornerLearner::new();
    cl.set_track(99, 4000); // synthetic track ID not hitting real track cache
    cl.clear_cache();

    // Build a uniformly distance-indexed 360-slot rectangular circuit with 4 sharp 90-deg turns
    // (4 straights of 78 slots + 4 tight 90-deg arcs of 12 slots = 360 slots)
    let mut spline = Vec::with_capacity(360);
    let push_line = |v: &mut Vec<[f32; 2]>, x0: f32, z0: f32, x1: f32, z1: f32, n: usize| {
        for i in 0..n {
            let t = i as f32 / n as f32;
            v.push([x0 + (x1 - x0) * t, z0 + (z1 - z0) * t]);
        }
    };
    let push_arc = |v: &mut Vec<[f32; 2]>, cx: f32, cz: f32, r: f32, a0: f32, a1: f32, n: usize| {
        for i in 0..n {
            let t = i as f32 / n as f32;
            let a = a0 + (a1 - a0) * t;
            v.push([cx + r * a.cos(), cz + r * a.sin()]);
        }
    };
    let q = std::f32::consts::FRAC_PI_2;
    push_line(&mut spline, 0.0, 0.0, 780.0, 0.0, 78);
    push_arc(&mut spline, 780.0, 60.0, 60.0, -q, 0.0, 12);
    push_line(&mut spline, 840.0, 60.0, 840.0, 540.0, 78);
    push_arc(&mut spline, 780.0, 540.0, 60.0, 0.0, q, 12);
    push_line(&mut spline, 780.0, 600.0, 0.0, 600.0, 78);
    push_arc(&mut spline, 0.0, 540.0, 60.0, q, std::f32::consts::PI, 12);
    push_line(&mut spline, -60.0, 540.0, -60.0, 60.0, 78);
    push_arc(&mut spline, 0.0, 60.0, 60.0, std::f32::consts::PI, std::f32::consts::PI + q, 12);
    assert_eq!(spline.len(), 360);
    cl.seed_from_spline(&spline, 0.33, 0.67);
    assert!(
        cl.corners.len() >= 4,
        "expected >=4 seeded turns, got {}",
        cl.corners.len()
    );

    // Observe player braking & turning through Turn 1
    let apex0 = cl.corners[0].apex_dist_m;
    for step in 0..12 {
        let d = (apex0 - 40.0).max(10.0) + (step as f32) * 8.0;
        let brake = if step < 5 { 0.85 } else { 0.0 };
        let throttle = if step >= 7 { 0.80 } else { 0.0 };
        let steer = if step < 8 { -0.45 } else { 0.0 };
        let spd = if step < 5 { 240 - step * 30 } else { 110 + (step - 5) * 18 };
        let gear = if step < 5 { 4 } else { 3 };
        cl.observe_player(0, false, false, d, 100.0 + step as f32 * 0.2, spd as u16, throttle, brake, steer, gear, 1, 100.0, 200.0);
    }
    assert!(cl.corners[0].brake_start_m.is_some());
    assert_eq!(cl.corners[0].target_gear, Some(3));
    assert_eq!(cl.corners[0].ref_apex_kmh, Some(110));
    cl.clear_cache();
}

#[tokio::test]
async fn zero_fake_data_guard_fp2_outlap_filter_and_pit_rejoin() {
    let mut eng = TelemetryEngine::new();
    let feats = FeatureToggles::default();

    // 1. Offline guard before packets arrive
    let ai = AIEngineer::new();
    let rep = ai.ask("Verstappen pakai ban apa?", &eng.state, &[], |_| {}).await;
    assert_eq!(rep.source, "Instant Pit-Wall");
    assert!(rep.text.contains("No live F1 2020 UDP telemetry"));

    // 2. FP2 Session + Participants + slow car on OUT LAP (must NOT fire slow_car alert!)
    let mut sess = Vec::new();
    write_hdr(&mut sess, 1, 0, 200.0);
    sess.resize(251, 0);
    sess[27] = 0;
    sess[28..30].copy_from_slice(&5793u16.to_le_bytes()); // Monza
    sess[30] = 2; // FP2
    sess[31] = 11; // Monza
    eng.ingest_packet(decode_packet(&sess).unwrap(), &feats);

    let mut parts = Vec::new();
    write_hdr(&mut parts, 4, 0, 200.1);
    parts.resize(1213, 0);
    parts[24] = 2;
    parts[25 + 1] = 7; // Hamilton
    let name_offset = 25 + 5;
    parts[name_offset..name_offset + 7].copy_from_slice(b"LankDev");
    let p1_offset = 25 + 54;
    parts[p1_offset + 1] = 9; // Verstappen
    eng.ingest_packet(decode_packet(&parts).unwrap(), &feats);

    let mut tel = Vec::new();
    write_hdr(&mut tel, 6, 0, 200.2);
    tel.resize(1307, 0);
    tel[24..26].copy_from_slice(&280u16.to_le_bytes()); // player 280 km/h
    tel[24 + 66..24 + 68].copy_from_slice(&25u16.to_le_bytes()); // car 1 slow 25 km/h
    eng.ingest_packet(decode_packet(&tel).unwrap(), &feats);

    let mut lap = Vec::new();
    write_hdr(&mut lap, 2, 0, 200.3);
    lap.resize(1190, 0);
    // LapData struct is 53 bytes per car: lapDistance@+32, carPosition@+44, currentLapNum@+45, driverStatus@+51, resultStatus@+52
    // Player car 0: P2, 1000m, Flying Lap
    lap[24 + 32..24 + 36].copy_from_slice(&1000.0f32.to_le_bytes());
    lap[24 + 44] = 2;
    lap[24 + 45] = 1;
    lap[24 + 51] = 1; // Flying Lap
    lap[24 + 52] = 2; // Active
    // Car 1: P1, 1150m (150m ahead!), Out Lap (driverStatus = 3)
    let c1 = 24 + 53;
    lap[c1 + 32..c1 + 36].copy_from_slice(&1150.0f32.to_le_bytes());
    lap[c1 + 44] = 1;
    lap[c1 + 45] = 1;
    lap[c1 + 51] = 3; // Out Lap -> MUST NOT trigger slow_car hazard!
    lap[c1 + 52] = 2;
    let (events, _) = eng.ingest_packet(decode_packet(&lap).unwrap(), &feats);
    assert!(
        !events.iter().any(|e| e.key == "slow_car_global"),
        "FP2 out-lap car should not trigger slow_car_global"
    );

    // Check instant bilingual queries while connected
    let ans = instant_tactical_answer("Verstappen di mana?", &eng.state).unwrap();
    assert!(ans.contains("Max Verstappen") && ans.contains("P1"));

    // Verify Q&A STILL answers accurately even if telemetry pauses >3.5s (connected=false) while session data exists!
    eng.state.connected = false;
    eng.state.tyres_wear = [12.5, 13.0, 18.2, 17.5];
    assert!(eng.state.has_session_data());
    let paused_instant = instant_tactical_answer("Verstappen di mana?", &eng.state).unwrap();
    assert!(paused_instant.contains("Max Verstappen") && paused_instant.contains("P1"));
    let paused_ai = ai.ask("Apa yang harus saya lakukan?", &eng.state, &[], |_| {}).await;
    assert!(
        !paused_ai.text.contains("No live F1 2020 UDP telemetry"),
        "Paused session should answer from live session snapshot, got: {}",
        paused_ai.text
    );
}

#[test]
fn probe_inputs_reports_valid_structures() {
    let probes = f1_2020_pitwall::audio::capture::probe_all_inputs(260);
    for (is_virt, id, name, n, rms, peak) in &probes {
        eprintln!("PROBE virt={is_virt} samples={n} rms={rms:.2} dBFS peak={peak:.6} name={name} id={id}");
    }
    if probes.is_empty() {
        eprintln!("No audio input devices found (headless/CI); skipping device assertion.");
        return;
    }
    assert!(!probes.is_empty());

    // Also test live AudioCaptureService initialization and auto-fallback over 1.5s
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let cfg = f1_2020_pitwall::config::AudioSettings::default();
    let svc = f1_2020_pitwall::audio::capture::AudioCaptureService::start(cfg, tx);
    for _ in 0..15 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        while let Ok(ev) = rx.try_recv() {
            eprintln!("CAPTURE_EVENT: {ev:?}");
        }
    }
    let st = svc.status();
    assert!(!st.device_name.is_empty());
}

#[test]
fn dsp_trim_speech_silence_keeps_voiced_span() {
    use f1_2020_pitwall::audio::dsp::trim_speech_silence;
    // 0.8s silence + 0.5s 440Hz tone + 0.8s silence at 16kHz
    let mut buf = vec![0.0002f32; 12_800];
    for i in 0..8_000 {
        buf.push(0.25 * (2.0 * std::f32::consts::PI * 440.0 * (i as f32) / 16_000.0).sin());
    }
    buf.extend(std::iter::repeat_n(0.0002f32, 12_800));
    let trimmed = trim_speech_silence(&buf);
    assert!(trimmed.len() < buf.len(), "Should trim leading/trailing silence");
    assert!(trimmed.len() >= 8_000 && trimmed.len() <= 16_500, "Unexpected trimmed length: {}", trimmed.len());
}

#[test]
fn practice_aero_balance_tyre_fuel_stint_and_instant_qa() {
    use f1_2020_pitwall::udp::packets::*;
    use f1_2020_pitwall::udp::Packet;

    let mut eng = TelemetryEngine::new();
    let feats = FeatureToggles::default();
    let hdr = |id: u8, t: f32| PacketHeader {
        packet_format: 2020,
        game_major_version: 1,
        game_minor_version: 18,
        packet_version: 1,
        packet_id: id,
        session_uid: 99887766,
        session_time: t,
        frame_identifier: (t * 20.0) as u32,
        player_car_index: 0,
        secondary_player_car_index: 255,
    };

    // 1. Setup packet: FW=5, RW=8
    let mut setups = vec![CarSetupData::default(); 22];
    setups[0].front_wing = 5;
    setups[0].rear_wing = 8;
    eng.ingest_packet(Packet::CarSetup(PacketCarSetupData { header: hdr(5, 10.0), car_setups: setups.clone() }), &feats);

    // 2. Lap 1 on track + initial CarStatus (fuel 40.0kg, wear 0%)
    let mut lap = vec![LapData::default(); 22];
    lap[0].car_position = 1;
    lap[0].current_lap_num = 1;
    lap[0].driver_status = 1; // Flying lap
    lap[0].result_status = 2; // Active
    lap[0].lap_distance = 1200.0;
    eng.ingest_packet(Packet::LapData(PacketLapData { header: hdr(2, 10.1), lap_data: lap.clone() }), &feats);

    let mut status = vec![CarStatusData::default(); 22];
    status[0].fuel_in_tank = 40.0;
    status[0].fuel_capacity = 110.0;
    status[0].fuel_remaining_laps = 3.0;
    status[0].actual_tyre_compound = 16; // Soft (C5)
    status[0].visual_tyre_compound = 16;
    status[0].tyres_wear = [0, 0, 0, 0];
    eng.ingest_packet(Packet::CarStatus(PacketCarStatusData { header: hdr(7, 10.2), car_status_data: status.clone() }), &feats);

    // 3. Simulate 20 high-speed corner samples with heavy front wheel_slip (understeer)
    for k in 0..20 {
        let t = 11.0 + k as f32 * 0.05;
        let mut ct = vec![CarTelemetryData::default(); 22];
        ct[0].speed = 215;
        ct[0].throttle = 0.72;
        ct[0].steer = 0.35;
        ct[0].brake = 0.0;
        ct[0].tyres_surface_temperature = [90, 90, 104, 103]; // fronts hotter
        ct[0].tyres_inner_temperature = [92, 92, 96, 95];
        eng.ingest_packet(Packet::CarTelemetry(PacketCarTelemetryData {
            header: hdr(6, t),
            car_telemetry_data: ct,
            button_status: 0,
            mfd_panel_index: 0,
            mfd_panel_index_secondary: 0,
            suggested_gear: 5,
        }), &feats);

        let mut cm = vec![CarMotionData::default(); 22];
        cm[0].g_force_lateral = 2.6;
        cm[0].world_forward_dir_z = 32767;
        cm[0].world_right_dir_x = 32767;
        eng.ingest_packet(Packet::Motion(PacketMotionData {
            header: hdr(0, t + 0.01),
            car_motion_data: cm,
            suspension_position: [0.0; 4],
            suspension_velocity: [0.0; 4],
            suspension_acceleration: [0.0; 4],
            wheel_speed: [60.0; 4],
            wheel_slip: [0.08, 0.08, 0.34, 0.33], // RL, RR, FL, FR -> fronts sliding
            local_velocity: [0.0; 3],
            angular_velocity: [0.0; 3],
            angular_acceleration: [0.0; 3],
            front_wheels_angle: 0.12,
        }), &feats);
    }

    assert!(eng.state.programme.aero.high_speed_samples >= 15);
    assert!(eng.state.programme.aero.high_speed_balance < -14.0, "got {}", eng.state.programme.aero.high_speed_balance);
    assert_eq!(eng.state.programme.aero.verdict, "High-Speed Understeer");
    assert!(eng.state.programme.aero.wing_advice.contains("+1 Front Wing (5 -> 6)"), "got {}", eng.state.programme.aero.wing_advice);

    // 4. Instant Q&A checks for Aero, Fuel/Lap, and Tyre Endurance
    let qa_aero = instant_tactical_answer("aero gimana, sayap depan kurang ga?", &eng.state).unwrap();
    assert!(qa_aero.contains("High-Speed Understeer") && qa_aero.contains("+1 Front Wing"));

    // 5. Complete Lap 1 & Lap 2 -> Fuel burn 1.85 kg/lap + Tyre endurance front vs rear wear
    status[0].fuel_in_tank = 38.15;
    status[0].tyres_wear = [2, 2, 4, 4];
    status[0].tyres_age_laps = 1;
    eng.ingest_packet(Packet::CarStatus(PacketCarStatusData { header: hdr(7, 92.0), car_status_data: status.clone() }), &feats);

    lap[0].current_lap_num = 2;
    lap[0].last_lap_time = 81.250;
    eng.ingest_packet(Packet::LapData(PacketLapData { header: hdr(2, 92.1), lap_data: lap.clone() }), &feats);

    status[0].fuel_in_tank = 36.25;
    status[0].tyres_wear = [4, 4, 8, 8];
    status[0].tyres_age_laps = 2;
    eng.ingest_packet(Packet::CarStatus(PacketCarStatusData { header: hdr(7, 174.0), car_status_data: status.clone() }), &feats);

    lap[0].current_lap_num = 3;
    lap[0].last_lap_time = 81.650;
    eng.ingest_packet(Packet::LapData(PacketLapData { header: hdr(2, 174.1), lap_data: lap.clone() }), &feats);

    let fa = &eng.state.programme.fuel_analysis;
    assert!(fa.avg_burn_per_lap_kg.is_some());
    assert!((fa.avg_burn_per_lap_kg.unwrap() - 1.875).abs() < 0.08, "avg burn: {:?}", fa.avg_burn_per_lap_kg);
    let te = &eng.state.programme.tyre_endurance;
    assert!(te.front_wear_per_lap > te.rear_wear_per_lap, "F {} vs R {}", te.front_wear_per_lap, te.rear_wear_per_lap);
    assert_eq!(eng.state.programme.stint.laps.len(), 2);
    assert!(eng.state.programme.stint.pace_deg_sec_per_lap.is_some());

    let qa_fuel = instant_tactical_answer("fuel per lap berapa?", &eng.state).unwrap();
    assert!(qa_fuel.contains("kg/lap"));
    let qa_tyre = instant_tactical_answer("ketahanan ban gimana?", &eng.state).unwrap();
    assert!(qa_tyre.contains("Front-limited") || qa_tyre.contains("front"));

    // 6. Wing damage guard suppresses misleading wing click recommendations
    status[0].front_left_wing_damage = 18;
    eng.ingest_packet(Packet::CarStatus(PacketCarStatusData { header: hdr(7, 175.0), car_status_data: status }), &feats);
    assert_eq!(eng.state.programme.aero.verdict, "Wing Damaged");
}
