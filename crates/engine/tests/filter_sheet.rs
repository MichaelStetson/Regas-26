//! BananaV's table-driven video effects at each of their presets, on the
//! sample picture: a contact sheet for looking at them (`target/telas`).
//!
//! `cargo test -p bv-engine --test filter_sheet -- --ignored`

use std::collections::BTreeMap;
use std::path::PathBuf;

use bv_engine::plugins::{PresetValue, own_presets};
use bv_timeline::{Effect, PluginFx, PluginParam, PluginValue};

const IDS: [&str; 48] = [
    "org.regas.TinyPlanet",
    "org.regas.Defocus",
    "org.regas.LinearBlur",
    "org.regas.QuickBlur",
    "org.regas.RadialBlur",
    "org.regas.SharpenFx",
    "org.regas.Median",
    "org.regas.MinMax",
    "org.regas.ConvolutionKernel",
    "org.regas.Spherize",
    "org.regas.Swirl",
    "org.regas.Threshold",
    "org.regas.Wave",
    "org.regas.PinchPunch",
    "org.regas.OffsetWrap",
    "org.regas.BlackRestore",
    "org.regas.BroadcastColors",
    "org.regas.ChannelBlend",
    "org.regas.ChromaBlur",
    "org.regas.MaskGenerator",
    "org.regas.LensCorrection",
    "org.regas.RadialPixelate",
    "org.regas.Deform",
    "org.regas.LabAdjust",
    "org.regas.SoftContrast",
    "org.regas.GradientMap",
    "org.regas.FillLight",
    "org.regas.LensFlare",
    "org.regas.Starburst",
    "org.regas.Glint",
    "org.regas.LightRays",
    "org.regas.FilmEffects",
    "org.regas.FilmGrain",
    "org.regas.Newsprint",
    "org.regas.TvSimulator",
    "org.regas.BumpMap",
    "org.regas.Denoise",
    "org.regas.Looks",
    "org.regas.BrightnessContrast",
    "org.regas.Levels",
    "org.regas.BlackAndWhite",
    "org.regas.Sepia",
    "org.regas.Invert",
    "org.regas.GaussianBlur",
    "org.regas.Vignette",
    "org.regas.Mirror",
    "org.regas.Glow",
    "org.regas.ChromaKeyer",
];

#[test]
#[ignore = "renders a contact sheet for visual review"]
fn filters_contact_sheet() {
    let (w, h) = (160u32, 90u32);
    let per_row = 4usize;
    let mut tiles: Vec<Vec<u8>> = Vec::new();
    for id in IDS {
        for preset in own_presets(id) {
            let params: BTreeMap<String, PluginParam> = preset
                .values
                .iter()
                .filter_map(|(name, v)| match v {
                    PresetValue::Num(n) => Some((
                        name.to_string(),
                        PluginParam {
                            value: PluginValue::Num(n.clone()),
                            keys: Vec::new(),
                        },
                    )),
                    _ => None,
                })
                .collect();
            let fx = PluginFx {
                id: id.to_string(),
                version: [1, 0],
                name: preset.name.to_string(),
                params,
            };
            let rgba = bv_engine::effect_sample(&[Effect::plugin(fx)], w, h);
            assert_eq!(rgba.len(), (w * h * 4) as usize, "{id} {}", preset.name);
            tiles.push(rgba);
        }
    }
    let rows = tiles.len().div_ceil(per_row);
    let width = w as usize * per_row;
    let height = h as usize * rows;
    let mut rgb = vec![0u8; width * height * 3];
    for (t, tile) in tiles.iter().enumerate() {
        let (tx, ty) = (t % per_row, t / per_row);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let s = (y * w as usize + x) * 4;
                let a = u32::from(tile[s + 3]);
                // Over a checkerboard where it is see-through.
                let check = if (x / 8 + y / 8) % 2 == 0 { 90 } else { 140 };
                let d = ((ty * h as usize + y) * width + tx * w as usize + x) * 3;
                for c in 0..3 {
                    rgb[d + c] = ((u32::from(tile[s + c]) * a + check * (255 - a)) / 255) as u8;
                }
            }
        }
    }
    let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
    ppm.extend_from_slice(&rgb);
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/telas");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("efeitos_folha.ppm"), ppm).unwrap();
    assert!(tiles.len() >= IDS.len(), "every effect has presets");
}
