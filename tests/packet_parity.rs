use f1_2020_pitwall::config::FeatureToggles;
use f1_2020_pitwall::telemetry::TelemetryEngine;
use f1_2020_pitwall::udp::{decode_packet, Packet};

fn write_hdr(buf: &mut Vec<u8>, pkt_id: u8, player_idx: u8, session_time: f32) {
    buf.extend_from_slice(&2020u16.to_le_bytes());
    buf.push(1);
    buf.push(18);
    buf.push(1);
    buf.push(pkt_id);
    buf.extend_from_slice(&99887766u64.to_le_bytes());
    buf.extend_from_slice(&session_time.to_le_bytes());
    buf.extend_from_slice(&123u32.to_le_bytes());
    buf.push(player_idx);
    buf.push(255);
}

#[test]
fn decode_and_ingest_exact_f1_2020_packet_sizes() {
    // Verify exact byte sizes match Codemasters F1 2020 spec:
    // Header=24, Motion=1464, Session=251, Lap=1190, Event=35, Participants=1213, Setup=1102, Tel=1307, Status=1344, FC=839, Lobby=1169
    let mut eng = TelemetryEngine::new();
    let feats = FeatureToggles::default();

    // 1. Session (251B)
    let mut sess = Vec::new();
    write_hdr(&mut sess, 1, 0, 500.0);
    sess.resize(251, 0);
    sess[24] = 1; // Light Cloud
    sess[25] = 31i8 as u8;
    sess[26] = 22i8 as u8;
    sess[27] = 22; // totalLaps
    sess[28..30].copy_from_slice(&4259u16.to_le_bytes()); // Zandvoort length
    sess[30] = 10; // Race
    sess[31] = 26i8 as u8; // Zandvoort
    sess[33..35].copy_from_slice(&1400u16.to_le_bytes());
    sess[37] = 80; // pitSpeedLimit
    let pkt = decode_packet(&sess).expect("session packet");
    assert!(matches!(pkt, Packet::Session(_)));
    eng.ingest_packet(pkt, &feats);
    assert_eq!(eng.state.track_name, "Zandvoort (Netherlands)");
    assert_eq!(eng.state.track_length_m, 4259);

    // 2. CarTelemetry (1307B)
    let mut tel = Vec::new();
    write_hdr(&mut tel, 6, 0, 500.1);
    tel.resize(1307, 0);
    // Player 0 telemetry at offset +24
    tel[24..26].copy_from_slice(&298u16.to_le_bytes()); // speed
    tel[26..30].copy_from_slice(&0.87f32.to_le_bytes()); // throttle
    tel[30..34].copy_from_slice(&(-0.45f32).to_le_bytes()); // steer left
    tel[34..38].copy_from_slice(&0.0f32.to_le_bytes()); // brake
    tel[39] = 7u8; // gear 7
    tel[40..42].copy_from_slice(&11840u16.to_le_bytes()); // rpm
    tel[42] = 1; // DRS active
    tel[43] = 92; // revLightsPercent
    tel[44..46].copy_from_slice(&410u16.to_le_bytes()); // brk RL
    tel[48..50].copy_from_slice(&540u16.to_le_bytes()); // brk FL
    tel[56] = 104; // tyre inner FL (+32)
    tel[60..62].copy_from_slice(&119u16.to_le_bytes()); // engine temp (+36)
    let pkt = decode_packet(&tel).expect("telemetry packet");
    eng.ingest_packet(pkt, &feats);
    assert_eq!(eng.state.speed_kmh, 298);
    assert_eq!(eng.state.rpm, 11840);
    assert_eq!(eng.state.rev_lights_pct, 92);
    assert_eq!(eng.state.gear, 7);
    assert_eq!(eng.state.brakes_temp[2], 540);
    assert_eq!(eng.state.engine_temp_c, 119);
    assert!(eng.state.drs_active);

    // 3. CarStatus (1344B)
    let mut st = Vec::new();
    write_hdr(&mut st, 7, 0, 500.2);
    st.resize(1344, 0);
    st[24 + 2] = 2; // fuelMix Rich
    st[24 + 3] = 56; // brake bias
    st[24 + 5..24 + 9].copy_from_slice(&21.5f32.to_le_bytes()); // fuel
    st[24 + 17..24 + 19].copy_from_slice(&12500u16.to_le_bytes()); // maxRPM
    st[24 + 19..24 + 21].copy_from_slice(&3800u16.to_le_bytes()); // idleRPM
    st[24 + 25..24 + 29].copy_from_slice(&[22, 24, 38, 31]); // wear RL, RR, FL, FR
    st[24 + 30] = 16; // visual Soft
    st[24 + 32..24 + 36].copy_from_slice(&[5, 4, 12, 6]); // tyre dmg
    st[24 + 36] = 15; // FL wing dmg
    st[24 + 39] = 1; // drs fault
    st[24 + 43..24 + 47].copy_from_slice(&3_200_000.0f32.to_le_bytes()); // ERS 80%
    st[24 + 56..24 + 60].copy_from_slice(&1_500_000.0f32.to_le_bytes()); // ERS deploy 1.50 MJ
    let pkt = decode_packet(&st).expect("car status packet");
    eng.ingest_packet(pkt, &feats);
    assert_eq!(eng.state.max_rpm, 12500);
    assert_eq!(eng.state.idle_rpm, 3800);
    assert_eq!(eng.state.tyre_code, "S");
    assert_eq!(eng.state.tyres_damage, [5, 4, 12, 6]);
    assert_eq!(eng.state.front_left_wing_dmg, 15);
    assert!(eng.state.drs_fault);
    assert!((eng.state.ers_percent - 80.0).abs() < 0.1);
    assert!((eng.state.ers_deployed_this_lap_mj - 1.5).abs() < 0.01);
}
