//! BananaV's effects as other OFX hosts get them: the `bananav-ofx`
//! binary built, put in a bundle, found and loaded from it.

use std::sync::Arc;

use bv_core::ImageRgbaF32;
use bv_ofx::{Animation, Binary, ClipSource, Context, Instance, RenderRequest, Setup, Value};

mod common;

/// A still picture as a clip.
struct Still(Arc<ImageRgbaF32>);

impl ClipSource for Still {
    fn picture(&self, _time: f64) -> Option<Arc<ImageRgbaF32>> {
        Some(Arc::clone(&self.0))
    }

    fn full_size(&self) -> (f64, f64) {
        (self.0.width as f64, self.0.height as f64)
    }
}

#[test]
fn the_bundle_loads_in_a_host_and_crops() {
    // Built as a vendor ships it, in a folder of its own.
    let dir = std::env::temp_dir().join(format!("bananav-ofx-bundle-{}", std::process::id()));
    common::bundle_in(&dir);
    let bundles = bv_ofx::plugin::find_bundles(&dir);
    assert_eq!(bundles.len(), 1);
    let binaries = bv_ofx::plugin::bundle_binaries(&bundles[0]);
    let bin = Binary::load(&binaries[0]).expect("it loads");
    let (plugins, failures) = bin.plugins().unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    // Banana Split's after BananaV's own.
    let (pack, own): (Vec<_>, Vec<_>) = plugins
        .iter()
        .map(|p| p.info.identifier.as_str())
        .partition(|id| id.starts_with("org.regas.fx."));
    assert!(pack.len() > 250, "{}", pack.len());
    let ids = own;
    assert_eq!(
        ids,
        [
            "org.regas.Crop",
            "org.regas.ColorCurves",
            "org.regas.ColorGrading",
            "org.regas.ColorCorrector",
            "org.regas.CookieCutter",
            "org.regas.LayerDimensionality",
            "org.regas.Pixelate",
            "org.regas.LutFilter",
            "org.regas.WhiteBalance",
            "org.regas.HslAdjust",
            "org.regas.PictureInPicture",
            "org.regas.SaturationAdjust",
            "org.regas.Border",
            "org.regas.BlackBarFill",
            "org.regas.UnsharpMask",
            "org.regas.AddNoise",
            "org.regas.Timecode",
            "org.regas.ColorBalance",
            "org.regas.ColorCorrectorSecondary",
            "org.regas.TitlesText",
            "org.regas.LinearWipe",
            "org.regas.ClockWipe",
            "org.regas.Iris",
            "org.regas.BarnDoor",
            "org.regas.VenetianBlinds",
            "org.regas.StarWipe",
            "org.regas.Push",
            "org.regas.Slide",
            "org.regas.Squeeze",
            "org.regas.Split",
            "org.regas.Swap",
            "org.regas.Zoom",
            "org.regas.Spiral",
            "org.regas.Flash",
            "org.regas.Dissolve",
            "org.regas.CrossEffect",
            "org.regas.Portals",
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
            "org.regas.Rays",
            "org.regas.LightRays",
            "org.regas.FilmEffects",
            "org.regas.FilmGrain",
            "org.regas.Newsprint",
            "org.regas.TvSimulator",
            "org.regas.BumpMap",
            "org.regas.Denoise",
            "org.regas.Looks",
            "org.regas.Checkerboard",
            "org.regas.ColorGradient",
            "org.regas.NoiseTexture",
            "org.regas.SolidColor",
            "org.regas.TestPattern",
            "org.regas.CreditRoll",
            "org.regas.Blinds3D",
            "org.regas.Cascade3D",
            "org.regas.FlyInOut3D",
            "org.regas.Shuffle3D",
            "org.regas.PageLoop",
            "org.regas.PagePeel",
            "org.regas.PageRoll",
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
            "org.regas.GLTransition",
            "org.regas.DisplacementMap",
            "org.regas.HeightMap",
            "org.regas.FlickerControl",
            "org.regas.MeshWarp",
            "org.regas.BezierMasking",
            "org.regas.ColorMatch",
            "org.regas.VideoStabilization",
            "org.regas.Stabilize",
            "org.regas.VideoStabilization360",
            "org.regas.SceneRotation",
            "org.regas.DualFishEyeStitching",
            "org.regas.Stereoscopic3DAdjust",
            "org.regas.SmartZoom",
            "org.regas.AiSmoothen",
            "org.regas.AiSharpen",
            "org.regas.AiDehaze",
            "org.regas.SlowMotion",
            "org.regas.MotionBlur",
            "org.regas.WarpFlow",
            "org.regas.GradientWipe"
        ]
    );
    // Half the width kept, from the right: VEGAS's Crop Left Half (its
    // middle at 0.75).
    let setup = Setup {
        frame_rate: 25.0,
        duration: 10.0,
        size: (8.0, 2.0),
        pixel_aspect: 1.0,
        interactive: false,
    };
    let inst = Instance::new(&plugins[0], Context::Filter, &setup).unwrap();
    inst.set_values(&[
        ("xCrop".into(), Animation::constant(Value::Num(vec![0.5]))),
        (
            "location".into(),
            Animation::constant(Value::Num(vec![0.75, 0.5])),
        ),
    ]);
    let white: Arc<dyn ClipSource> =
        Arc::new(Still(Arc::new(ImageRgbaF32::filled(8, 2, [1.0; 4]))));
    let req = RenderRequest {
        time: 0.0,
        width: 8,
        height: 2,
        scale: 1.0,
        draft: false,
        interactive: false,
        sequential: false,
        timeline: None,
    };
    let out = inst.render_with(&[("Source", white)], &[], &req).unwrap();
    assert_eq!(out.pixel(3, 0), [0.0; 4]);
    assert_eq!(out.pixel(4, 0), [1.0; 4]);
    drop(inst);
    // A transition in the host: Linear Wipe halfway, left to right, from
    // red to blue.
    let wipe = plugins
        .iter()
        .find(|p| p.info.identifier == "org.regas.LinearWipe")
        .expect("the wipe");
    let inst = Instance::new(wipe, Context::Transition, &setup).unwrap();
    let solid = |c: [f32; 4]| -> Arc<dyn ClipSource> {
        Arc::new(Still(Arc::new(ImageRgbaF32::filled(8, 2, c))))
    };
    let half = Animation::constant(Value::Num(vec![0.5]));
    let out = inst
        .render_with(
            &[
                ("SourceFrom", solid([1.0, 0.0, 0.0, 1.0])),
                ("SourceTo", solid([0.0, 0.0, 1.0, 1.0])),
            ],
            &[("Transition".to_string(), half)],
            &req,
        )
        .unwrap();
    assert_eq!(
        out.pixel(1, 0),
        [0.0, 0.0, 1.0, 1.0],
        "the left: the second"
    );
    assert_eq!(
        out.pixel(6, 1),
        [1.0, 0.0, 0.0, 1.0],
        "the right: the first"
    );
    drop(inst);
    // Gradient Wipe, its gradient picture not given: the first picture at
    // the start, the second at the end.
    let gradient = plugins
        .iter()
        .find(|p| p.info.identifier == "org.regas.GradientWipe")
        .expect("the gradient wipe");
    let inst = Instance::new(gradient, Context::Transition, &setup).unwrap();
    for (at, c) in [(0.0, [1.0, 0.0, 0.0, 1.0]), (1.0, [0.0, 0.0, 1.0, 1.0])] {
        let out = inst
            .render_with(
                &[
                    ("SourceFrom", solid([1.0, 0.0, 0.0, 1.0])),
                    ("SourceTo", solid([0.0, 0.0, 1.0, 1.0])),
                ],
                &[(
                    "Transition".to_string(),
                    Animation::constant(Value::Num(vec![at])),
                )],
                &req,
            )
            .unwrap();
        assert_eq!(out.pixel(1, 0), c);
        assert_eq!(out.pixel(6, 1), c);
    }
    drop(inst);
    let _ = std::fs::remove_dir_all(&dir);
}
