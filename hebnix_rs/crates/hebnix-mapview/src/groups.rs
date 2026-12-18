//! Scenery groups, sorted exactly as Hebnix's arena background swapper sorts them
//! (`patcher::arena_scenery`): the same ids, share-code letters and name rules, so a plan made
//! here means the same thing in Hebnix.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    Sky,
    Fog,
    Lighting,
    Mountains,
    Trees,
    Buildings,
    Water,
    Effects,
    Grading,
}

impl Group {
    pub const ALL: [Group; 9] = [
        Group::Sky,
        Group::Fog,
        Group::Lighting,
        Group::Mountains,
        Group::Trees,
        Group::Buildings,
        Group::Water,
        Group::Effects,
        Group::Grading,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Group::Sky => "sky",
            Group::Fog => "fog",
            Group::Lighting => "lighting",
            Group::Mountains => "mountains",
            Group::Trees => "trees",
            Group::Buildings => "buildings",
            Group::Water => "water",
            Group::Effects => "effects",
            Group::Grading => "grading",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|g| g.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Group::Sky => "Sky",
            Group::Fog => "Fog & haze",
            Group::Lighting => "Sun & sky light",
            Group::Mountains => "Mountains & terrain",
            Group::Trees => "Trees & plants",
            Group::Buildings => "Buildings & city",
            Group::Water => "Water",
            Group::Effects => "Ambient effects",
            Group::Grading => "Colour grading",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Group::Sky => "Sky dome, clouds, moon and stars",
            Group::Fog => "Height fog and fog layers around the arena",
            Group::Lighting => "Sun, sky light and sun glare. Lights the cars and ball",
            Group::Mountains => "Hills, mountains, cliffs, rocks and ground outside the arena",
            Group::Trees => "Trees, bushes, grass clumps and other plants",
            Group::Buildings => "Buildings, roads, bridges, signs and city skylines",
            Group::Water => "Oceans, lakes, rivers, fountains, waterfalls and lava",
            Group::Effects => "Light beams, birds, falling leaves, snow and other ambient effects",
            Group::Grading => "The map's colour, contrast, bloom and depth of field",
        }
    }

    /// One letter per group in Hebnix share codes.
    pub fn code(self) -> char {
        match self {
            Group::Sky => 's',
            Group::Fog => 'f',
            Group::Lighting => 'l',
            Group::Mountains => 'm',
            Group::Trees => 't',
            Group::Buildings => 'b',
            Group::Water => 'w',
            Group::Effects => 'e',
            Group::Grading => 'g',
        }
    }

    pub fn from_code(code: char) -> Option<Self> {
        Self::ALL.into_iter().find(|g| g.code() == code)
    }
}

fn any(name: &str, hints: &[&str]) -> bool {
    hints.iter().any(|hint| name.contains(hint))
}

/// Pieces of the playable arena and its shell. Never hidden, never streamed in.
fn arena_piece(n: &str) -> bool {
    any(
        n,
        &[
            "goal", "field_", "field.", "field-", "cs_field", "playingfield", "playfield", "pitch",
            "soccar", "boostpad", "boost_pad", "collision", "centerpiece", "fieldwall", "fieldfloor",
            "grassfield", "stadium", "arena", "cage", "seat", "bleacher", "crowd", "stands",
            "centerwall", "staircasewall", "path_lowpoly_wall", "ball_", "circle_sprite", "egg",
            "simplicity_", "lattice", "hexshell", "netpost", "netline", "_net", "side_trim",
            "side_frame", "fieldframe", "oobfloor", "ramp", "quarterpipe", "matineecam", "adframe",
            "advert", "grass_1x1", "grass_base", "grass_side", "grass_corner", "grass_goal",
        ],
    ) || n == "net"
}

fn fog_like(n: &str) -> bool {
    any(n, &["fog", "mist", "haze", "smoke", "steam"])
}

fn sky_like(n: &str) -> bool {
    !any(n, &["skyscraper", "skyway", "skyline", "skylight"])
        && (any(n, &["skysphere", "skydome", "skybox", "sky_rift", "cloud", "moon", "aurora", "starfield", "galaxy", "nebula", "planet"])
            || n.starts_with("sky")
            || n.starts_with("sm_sky"))
}

/// The group of a mesh by its asset name; None for arena pieces and anything unrecognised.
pub fn mesh_group(mesh: &str) -> Option<Group> {
    let n = mesh.to_ascii_lowercase();
    if fog_like(&n) {
        return Some(Group::Fog);
    }
    if arena_piece(&n) {
        return None;
    }
    if sky_like(&n) {
        return Some(Group::Sky);
    }
    if any(&n, &["lightcone", "lightbeam", "searchlight", "godray", "sunshaft", "sunplane", "lightshaft", "spotlightbeam", "seagull", "flock", "bird", "crow", "fish", "drone", "blimp", "airplane", "propplane", "balloon"]) {
        return Some(Group::Effects);
    }
    if any(&n, &["building", "bld_", "skyscraper", "skyline", "castle", "bridge", "pier", "lighthouse", "house", "cabin", "dock", "boat", "tower", "temple", "pagoda", "condo", "motel", "office", "highrise", "shop", "hut_", "warehouse", "garage", "factory", "silo", "station"]) {
        return Some(Group::Buildings);
    }
    if (n.contains("tree") && !n.contains("street"))
        || any(&n, &["palm", "bush", "plant", "foliage", "ivy", "grass_clump", "oob_grass", "poplar", "juniper", "lombardy", "hedge", "topiary", "vine", "leaf", "leaves", "flower", "cactus", "lilypad", "kelp", "coral", "seaweed", "shrub", "fern", "garden"])
    {
        return Some(Group::Trees);
    }
    if any(&n, &["water", "ocean", "lake", "river", "pond", "moat", "waterfall", "lava", "fountain", "seawater", "_sea", "sea_"]) {
        return Some(Group::Water);
    }
    if any(&n, &["mountain", "hills", "hill_", "terrain", "landscape", "cliff", "canyon", "mesa", "dune", "rock", "island", "volcano", "crater", "glacier", "iceberg", "snowbank", "snowpile", "icicle"]) {
        return Some(Group::Mountains);
    }
    if any(&n, &["city", "road", "street", "sidewalk", "freeway", "highway", "monorail", "subway", "train", "tram", "roof", "loft", "sign", "billboard", "powerline", "antenna", "satdish", "crane", "ferris", "coaster", "scraper", "statue", "fence", "mall", "arcade"]) {
        return Some(Group::Buildings);
    }
    None
}

/// Actors that take part in a match; their components stay out of every group.
pub fn gameplay_actor_class(class: &str) -> bool {
    let n = class.to_ascii_lowercase();
    ["gameevent", "gameinfo", "goal", "pylon_soccar", "playerstart", "spawnpoint", "spectatorvolume", "trigger", "vehiclepickup", "boostpickup"]
        .iter()
        .any(|hint| n.contains(hint))
        || n.contains("fxactor")
}

/// Ambient particle effects by their template and owners; goal, boost and ball effects stay out.
pub fn particle_group(description: &str) -> Option<Group> {
    let d = description.to_ascii_lowercase();
    if any(&d, &["boost", "explosion", "goal", "pickup", "ball", "centerpiece", "confetti", "celebration", "firework", "demolish", "replay"]) {
        return None;
    }
    Some(if fog_like(&d) { Group::Fog } else { Group::Effects })
}

/// Streaming slots holding things a player sees.
pub fn visible_slot(name: &str) -> bool {
    !any(&name.to_ascii_lowercase(), &["sfx", "audio", "sound", "ambient", "tutorial"])
}
