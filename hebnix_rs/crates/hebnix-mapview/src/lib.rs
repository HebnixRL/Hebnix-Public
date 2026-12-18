//! Rocket League map viewer core: reads cooked map packages with Hebnix's UPK keys, pulls out
//! static mesh geometry and where each mesh is placed, sorts placements into the same scenery
//! groups as Hebnix's arena background swapper, and previews background mixes.

pub mod catalog;
pub mod groups;
pub mod lightmap;
pub mod mesh;
pub mod particle;
pub mod scene;
pub mod texture;
pub mod upk;
