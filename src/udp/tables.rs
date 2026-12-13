//! Official Codemasters F1 2020 lookup tables (tracks, teams, drivers, compounds, penalties, surfaces).

pub fn track_name(id: i8) -> String {
    match id {
        0 => "Melbourne (Australia)".into(),
        1 => "Paul Ricard (France)".into(),
        2 => "Shanghai (China)".into(),
        3 => "Sakhir (Bahrain)".into(),
        4 => "Catalunya (Spain)".into(),
        5 => "Monaco".into(),
        6 => "Montreal (Canada)".into(),
        7 => "Silverstone (UK)".into(),
        8 => "Hockenheim (Germany)".into(),
        9 => "Hungaroring (Hungary)".into(),
        10 => "Spa-Francorchamps (Belgium)".into(),
        11 => "Monza (Italy)".into(),
        12 => "Marina Bay (Singapore)".into(),
        13 => "Suzuka (Japan)".into(),
        14 => "Yas Marina (Abu Dhabi)".into(),
        15 => "COTA Austin (USA)".into(),
        16 => "Interlagos (Brazil)".into(),
        17 => "Red Bull Ring (Austria)".into(),
        18 => "Sochi (Russia)".into(),
        19 => "Mexico City (Mexico)".into(),
        20 => "Baku (Azerbaijan)".into(),
        21 => "Sakhir Short".into(),
        22 => "Silverstone Short".into(),
        23 => "Texas Short".into(),
        24 => "Suzuka Short".into(),
        25 => "Hanoi (Vietnam)".into(),
        26 => "Zandvoort (Netherlands)".into(),
        _ => format!("Track #{id}"),
    }
}

pub fn session_type_name(id: u8) -> &'static str {
    match id {
        1 => "FP1",
        2 => "FP2",
        3 => "FP3",
        4 => "Short Practice",
        5 => "Q1",
        6 => "Q2",
        7 => "Q3",
        8 => "Short Quali",
        9 => "One-Shot Quali",
        10 => "Race",
        11 => "Race 2",
        12 => "Race 3",
        13 => "Time Trial",
        _ => "Unknown",
    }
}

pub fn weather_name(id: u8) -> &'static str {
    match id {
        0 => "Clear",
        1 => "Light Cloud",
        2 => "Overcast",
        3 => "Light Rain",
        4 => "Heavy Rain",
        5 => "Storm",
        _ => "Unknown",
    }
}

pub fn safety_car_name(id: u8) -> &'static str {
    match id {
        0 => "Normal",
        1 => "Safety Car",
        2 => "Virtual Safety Car",
        3 => "Formation Lap",
        _ => "Normal",
    }
}

pub fn actual_compound_name(id: u8) -> &'static str {
    match id {
        16 => "Soft (C5)",
        17 => "Soft (C4)",
        18 => "Medium (C3)",
        19 => "Hard (C2)",
        20 => "Hard (C1)",
        7 => "Intermediate",
        8 => "Full Wet",
        9 => "Dry Classic",
        10 => "Wet Classic",
        11 => "Super Soft (F2)",
        12 => "Soft (F2)",
        13 => "Medium (F2)",
        14 => "Hard (F2)",
        15 => "Wet (F2)",
        _ => "",
    }
}

pub fn visual_compound_name(id: u8) -> &'static str {
    match id {
        16 | 20 => "Soft",
        17 | 21 => "Medium",
        18 | 22 => "Hard",
        7 => "Intermediate",
        8 => "Wet",
        19 => "Super Soft",
        _ => "",
    }
}

pub fn compound_code(label: &str) -> &'static str {
    let low = label.to_ascii_lowercase();
    if low.contains("super soft") {
        "SS"
    } else if low.contains("soft") {
        "S"
    } else if low.contains("medium") {
        "M"
    } else if low.contains("hard") {
        "H"
    } else if low.contains("inter") {
        "I"
    } else if low.contains("wet") {
        "W"
    } else {
        "-"
    }
}

pub fn driver_status_name(id: u8) -> &'static str {
    match id {
        0 => "In Garage",
        1 => "Flying Lap",
        2 => "In Lap",
        3 => "Out Lap",
        4 => "On Track",
        _ => "On Track",
    }
}

pub fn result_status_name(id: u8) -> &'static str {
    match id {
        0 => "Invalid",
        1 => "Inactive",
        2 => "Active",
        3 => "Finished",
        4 => "DNF",
        5 => "DSQ",
        6 => "NC",
        _ => "Inactive",
    }
}

pub fn surface_type_name(id: u8) -> &'static str {
    match id {
        0 => "Tarmac",
        1 => "Rumble Strip",
        2 => "Concrete",
        3 => "Rock",
        4 => "Gravel",
        5 => "Mud",
        6 => "Sand",
        7 => "Grass",
        8 => "Water",
        9 => "Cobblestone",
        10 => "Metal",
        11 => "Ridged",
        _ => "Unknown",
    }
}

pub fn is_off_track_surface(id: u8) -> bool {
    matches!(id, 3..=8)
}

pub fn fuel_mix_name(id: u8) -> &'static str {
    match id {
        0 => "Lean",
        1 => "Standard",
        2 => "Rich",
        3 => "Max",
        _ => "Standard",
    }
}

pub fn ers_mode_name(id: u8) -> &'static str {
    match id {
        0 => "None",
        1 => "Medium",
        2 => "Hotlap",
        3 => "Overtake",
        _ => "Medium",
    }
}

pub fn fia_flag_name(id: i8) -> &'static str {
    match id {
        -1 => "Unknown",
        0 => "None",
        1 => "Green",
        2 => "Blue",
        3 => "Yellow",
        4 => "Red",
        _ => "None",
    }
}

pub fn penalty_type_name(id: u8) -> &'static str {
    match id {
        0 => "Drive through",
        1 => "Stop Go",
        2 => "Grid penalty",
        3 => "Penalty reminder",
        4 => "Time penalty",
        5 => "Warning",
        6 => "Disqualified",
        7 => "Removed from formation lap",
        8 => "Parked too long timer",
        9 => "Tyre regulations",
        10 => "This lap invalidated",
        11 => "This and next lap invalidated",
        12 => "This lap invalidated without reason",
        13 => "This and next lap invalidated without reason",
        14 => "This and previous lap invalidated",
        15 => "This and previous lap invalidated without reason",
        16 => "Retired",
        17 => "Black flag timer",
        _ => "Penalty",
    }
}

pub fn team_name(id: u8) -> &'static str {
    match id {
        0 => "Mercedes",
        1 => "Ferrari",
        2 => "Red Bull Racing",
        3 => "Williams",
        4 => "Racing Point",
        5 => "Renault",
        6 => "AlphaTauri",
        7 => "Haas",
        8 => "McLaren",
        9 => "Alfa Romeo",
        255 => "My Team",
        41 => "F1 Generic car",
        _ => "F1 Team",
    }
}

pub fn driver_name(id: u8) -> &'static str {
    match id {
        0 => "Carlos Sainz",
        1 => "Daniil Kvyat",
        2 => "Daniel Ricciardo",
        6 => "Kimi Räikkönen",
        7 => "Lewis Hamilton",
        9 => "Max Verstappen",
        10 => "Nico Hulkenberg",
        11 => "Kevin Magnussen",
        12 => "Romain Grosjean",
        13 => "Sebastian Vettel",
        14 => "Sergio Perez",
        15 => "Valtteri Bottas",
        17 => "Esteban Ocon",
        19 => "Lance Stroll",
        45 => "Artem Markelov",
        46 => "Tadasuke Makino",
        47 => "Sean Gelael",
        48 => "Nyck De Vries",
        49 => "Jack Aitken",
        50 => "George Russell",
        51 => "Maximilian Günther",
        52 => "Nirei Fukuzumi",
        53 => "Luca Ghiotto",
        54 => "Lando Norris",
        55 => "Sérgio Sette Câmara",
        56 => "Louis Delétraz",
        57 => "Antonio Fuoco",
        58 => "Charles Leclerc",
        59 => "Pierre Gasly",
        62 => "Alexander Albon",
        63 => "Nicholas Latifi",
        74 => "Antonio Giovinazzi",
        75 => "Robert Kubica",
        78 => "Nobuharu Matsushita",
        79 => "Nikita Mazepin",
        80 => "Guanyu Zhou",
        81 => "Mick Schumacher",
        82 => "Callum Ilott",
        83 => "Juan Manuel Correa",
        84 => "Jordan King",
        85 => "Mahaveer Raghunathan",
        86 => "Tatiana Calderón",
        87 => "Anthoine Hubert",
        88 => "Giuliano Alesi",
        89 => "Ralph Boschung",
        _ => "",
    }
}

pub fn make_driver_code(full_name: &str, is_player: bool) -> String {
    if is_player {
        return "YOU".into();
    }
    let clean = full_name.trim();
    if clean.is_empty() || clean == "-" {
        return "DRV".into();
    }
    let last = clean.split_whitespace().last().unwrap_or(clean);
    let ascii: String = last
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(3)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if ascii.is_empty() { "DRV".into() } else { ascii }
}
