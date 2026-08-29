//! End-to-end pipeline tests over an on-disk fixture pack (spec section 32).

use std::io::Write;

use safir_core::PackContext;
use safir_core::analyzer::Confidence;
use safir_core::engine::{ConversionOptions, Engine, ResourcePackAdapter};
use safir_core::validator;

/// Build a small but complete vanilla-style pack directory.
fn build_fixture(root: &std::path::Path) -> std::io::Result<()> {
    let put = |rel: &str, bytes: &[u8]| {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, bytes)
    };

    put(
        "pack.mcmeta",
        br#"{"pack":{"pack_format":34,"description":"fixture"}}"#,
    )?;
    // 2x2 red PNG
    let png = red_png_2x2()?;
    put("assets/minecraft/textures/item/ruby.png", &png)?;
    put("assets/minecraft/textures/item/gem_block.png", &png)?;
    put(
        "assets/minecraft/models/item/ruby.json",
        br#"{ "parent": "minecraft:item/generated",
              "textures": { "layer0": "minecraft:item/ruby" },
              "overrides": [ { "predicate": { "custom_model_data": 1 }, "model": "minecraft:item/ruby_shiny" } ] }"#,
    )?;
    put(
        "assets/minecraft/models/item/ruby_shiny.json",
        br##"{ "parent": "minecraft:item/generated",
              "textures": { "layer0": "minecraft:item/ruby" },
              "elements": [ { "from": [1,1,1], "to": [5,5,5],
                              "faces": { "north": { "texture": "#layer0", "uv": [0,0,4,4] } } } ] }"##,
    )?;
    put(
        "assets/minecraft/font/default.json",
        br#"{ "providers": [
               { "type": "bitmap", "file": "font/star.png", "ascent": 7, "chars": ["A"] },
               { "type": "ttf", "file": "font/custom.ttf", "shift": [0,1,0] }
             ] }"#,
    )?;
    put(
        "assets/minecraft/sounds.json",
        br#"{ "item.ruby.ping": { "category": "player", "sounds": ["items/ruby/ping"] } }"#,
    )?;
    Ok(())
}

fn red_png_2x2() -> Result<Vec<u8>, std::io::Error> {
    let mut buf = Vec::new();
    {
        let image = image::DynamicImage::new_rgb8(2, 2);
        image
            .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .map_err(std::io::Error::other)?;
    }
    Ok(buf)
}

#[allow(dead_code)]
fn make_zip(pack_dir: &std::path::Path, zip_path: &std::path::Path) -> std::io::Result<()> {
    let file = std::fs::File::create(zip_path)?;
    let mut writer = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let options = zip::write::SimpleFileOptions::default();
    for entry in walkdir_like(pack_dir)? {
        writer.start_file(entry.replace('\\', "/"), options)?;
        writer.write_all(&std::fs::read(pack_dir.join(&entry))?)?;
    }
    writer.finish()?;
    Ok(())
}

// walkdir-free reimplementation to keep dev-deps tiny.
#[allow(dead_code)]
fn walkdir_like(dir: &std::path::Path) -> Result<Vec<String>, std::io::Error> {
    let mut out = Vec::new();
    fn visit(
        base: &std::path::Path,
        current: &std::path::Path,
        out: &mut Vec<String>,
    ) -> Result<(), std::io::Error> {
        for entry in std::fs::read_dir(current)? {
            let entry = entry?;
            let rel = entry
                .path()
                .strip_prefix(base)
                .map_err(std::io::Error::other)?
                .to_string_lossy()
                .to_string();
            if entry.file_type()?.is_dir() {
                visit(base, &entry.path(), out)?;
            } else {
                out.push(rel);
            }
        }
        Ok(())
    }
    visit(dir, dir, &mut out)?;
    Ok(out)
}

#[test]
fn analyzer_counts_fixture_assets() {
    let tmp = tempfile::tempdir().unwrap();
    build_fixture(tmp.path()).unwrap();
    let ctx = PackContext::load(tmp.path()).unwrap();

    let report = safir_core::analyzer::analyze(&ctx);
    assert_eq!(report.counts.textures, 2);
    assert_eq!(report.counts.models, 2);
    assert_eq!(report.counts.item_models, 2);
    assert_eq!(report.counts.fonts, 1);
    assert_eq!(
        report.counts.glyphs, 1,
        "only bitmap provider expands chars"
    );
    assert_eq!(report.counts.sounds, 1);
    assert_eq!(report.counts.sound_files, 0, "ogg intentionally missing");

    let vanilla = report
        .plugins
        .iter()
        .find(|p| p.id == "vanilla")
        .expect("vanilla detected");
    assert_eq!(vanilla.confidence, Confidence::High);
}

#[test]
fn engine_converts_fixture_to_mcpack() {
    let tmp = tempfile::tempdir().unwrap();
    build_fixture(tmp.path()).unwrap();
    let out = tmp.path().join("out.mcpack");

    let ctx = PackContext::load(tmp.path()).unwrap();
    let engine = Engine::new(ConversionOptions {
        output: Some(out.clone()),
        ..Default::default()
    });
    let report = engine
        .run(&ctx, &safir_integrations::default_registry(), None)
        .unwrap();

    assert!(out.is_file(), ".mcpack written");
    assert!(report.assets_converted > 0);
    assert_eq!(
        report.validation.errors(),
        0,
        "{:?}",
        report.validation.issues
    );

    // Reopen and deep-check contents.
    let packed = PackContext::from_zip(&out).unwrap();
    assert!(packed.contains("manifest.json"));
    let manifest = packed.get("manifest.json").unwrap();
    let manifest_value: serde_json::Value = serde_json::from_slice(&manifest.bytes).unwrap();
    let header_uuid = manifest_value["header"]["uuid"].as_str().unwrap();
    assert!(uuid_ok(header_uuid));
    assert!(packed.contains("textures/item/ruby.png"));
    assert!(
        packed.paths().iter().any(|p| p.ends_with(".geo.json")),
        "element-bearing model rebuilt as geometry"
    );

    // Validate the reopened archive itself.
    let packed_files: Vec<_> = packed.iter().collect();
    let validation = validator::validate_files(
        packed_files
            .iter()
            .map(|f| (f.path.as_str(), f.bytes.as_slice())),
    );
    assert!(validation.passed(), "{}", validation.summary());
}

#[test]
fn missing_sound_reference_warns_not_fails() {
    let tmp = tempfile::tempdir().unwrap();
    build_fixture(tmp.path()).unwrap();
    let ctx = PackContext::load(tmp.path()).unwrap();

    let adapter = safir_integrations::vanilla::VanillaAdapter;
    let output = adapter.parse(&ctx).unwrap();
    assert!(!output.ir.sounds.is_empty());

    // The sound event exists but its ogg does not: expect exactly one warning
    // surfaced from the *engine* diagnostics after a run instead of failure.
    let engine = Engine::default();
    let report = engine
        .run(&ctx, &safir_integrations::default_registry(), None)
        .unwrap();
    let warnings = report.diagnostics.list();
    assert!(
        warnings.iter().any(|d| d.code == "missing_sound_file"),
        "missing ogg must warn: {warnings:?}"
    );
    assert_eq!(report.validation.errors(), 0);
}

#[test]
fn craftengine_parses_yaml_item_and_model() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("contents/demo");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ruby.yml"), "id: ruby\ntype: item\nitem: DIAMOND\nmodel:\n  id: demo:ruby\n  parent: item/generated\n  textures:\n    layer0: demo:item/ruby\ntexture: assets/demo/textures/item/ruby.png\nsound: demo:item.ruby").unwrap();
    let ctx = PackContext::load(tmp.path()).unwrap();
    let adapter = safir_integrations::craftengine::CraftEngineAdapter;
    let output = adapter.parse(&ctx).unwrap();
    assert!(
        output.ir.items.values().any(|item| item.id == "demo:ruby"),
        "items: {:?}",
        output.ir.items.keys().collect::<Vec<_>>()
    );
    assert!(output.ir.java_models.contains_key("demo:ruby"));
    assert!(!output.ir.textures.is_empty());
    assert!(!output.ir.sounds.is_empty());
}

#[test]
fn craftengine_parses_nested_block_furniture_and_glyphs() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("contents/demo");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("resources.yml"),
        r#"
resources:
  block:
    id: copper_lamp
    block: minecraft:lantern
    model: { id: demo:copper_lamp }
  furniture:
    id: chair
    furniture: true
    model: { id: demo:chair }
  font:
    id: demo:font
    glyphs:
      e001: { texture: demo:font/star.png, width: 8, height: 8, ascent: 7 }
"#,
    )
    .unwrap();
    let ctx = PackContext::load(tmp.path()).unwrap();
    let output = safir_integrations::craftengine::CraftEngineAdapter
        .parse(&ctx)
        .unwrap();
    assert!(output.ir.blocks.contains_key("demo:copper_lamp"));
    assert!(output.ir.furniture.contains_key("demo:chair"));
    assert!(
        output
            .ir
            .fonts
            .values()
            .any(|font| font.glyphs.contains_key("e001"))
    );
}

#[test]
fn bettermodels_parses_hierarchy_and_cube_uv() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("bettermodels/models");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("dragon.json"), r#"{
      "id":"dragon", "texture_width":128, "texture_height":64,
      "bones":[{"name":"root","pivot":[0,1,0],"children":[{"name":"wing","parent":"root","cubes":[{"from":[0,0,0],"to":[4,2,1],"faces":{"north":{"uv":[0,0,4,2],"texture":"dragon.png"}}}]}]}]
    }"#).unwrap();
    let ctx = PackContext::load(tmp.path()).unwrap();
    let output = safir_integrations::bettermodels::BetterModelsAdapter
        .parse(&ctx)
        .unwrap();
    let geometry = output.ir.geometries.get("bettermodels_dragon").unwrap();
    assert_eq!(geometry.bones.len(), 2);
    assert_eq!(geometry.bones[1].parent.as_deref(), Some("root"));
    assert_eq!(
        geometry.bones[1].cubes[0].face_uvs["north"],
        [0.0, 0.0, 4.0, 2.0]
    );
}

#[test]
fn bettermodels_parses_animation_tracks() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("bettermodels");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("animated.json"), r#"{
      "id":"animated", "cubes":[{"from":[0,0,0],"to":[1,1,1]}],
      "animations":{"idle":{"duration":2.0,"loop":"loop","bones":{"root":{"rotation":{"interpolation":"smooth","keyframes":[{"time":0,"value":[0,0,0]},{"time":2,"value":[0,20,0]}]}}}}}
    }"#).unwrap();
    let ctx = PackContext::load(tmp.path()).unwrap();
    let output = safir_integrations::bettermodels::BetterModelsAdapter
        .parse(&ctx)
        .unwrap();
    let animation = output.ir.animations.get("animation.animated.idle").unwrap();
    assert_eq!(animation.length_seconds, 2.0);
    assert_eq!(animation.loop_mode, safir_core::ir::LoopMode::Loop);
    assert_eq!(
        animation.bones["root"]
            .rotation
            .as_ref()
            .unwrap()
            .interpolation,
        safir_core::ir::Interpolation::Smooth
    );
}

#[test]
fn customnameplates_parses_glyphs_and_textures() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("customnameplates/nameplates");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.yml"),
        r#"
font:
  id: demo:main
  glyphs:
    E001: { texture: demo/font/star.png, width: 8, height: 8, ascent: 7 }
nameplate:
  id: demo:title
  texture: demo/font/title.png
"#,
    )
    .unwrap();
    let ctx = PackContext::load(tmp.path()).unwrap();
    let output = safir_integrations::customnameplates::CustomNameplatesAdapter
        .parse(&ctx)
        .unwrap();
    let font = output.ir.fonts.get("demo:main").unwrap();
    assert_eq!(font.glyphs["E001"].codepoint, 0xE001);
    assert!(
        output
            .ir
            .textures
            .values()
            .any(|t| t.source == "customnameplates")
    );
    assert!(output.ir.nameplates.contains_key("demo:title"));
}

#[test]
fn geyser_sidecars_are_generated_and_validated() {
    let tmp = tempfile::tempdir().unwrap();
    build_fixture(tmp.path()).unwrap();
    let out = tmp.path().join("geyser.mcpack");
    let ctx = PackContext::load(tmp.path()).unwrap();
    let report = Engine::new(ConversionOptions {
        output: Some(out.clone()),
        geyser: true,
        ..Default::default()
    })
    .run(&ctx, &safir_integrations::default_registry(), None)
    .unwrap();
    assert!(
        report.validation.passed(),
        "{}",
        report.validation.summary()
    );
    let packed = PackContext::from_zip(&out).unwrap();
    assert!(packed.contains("geyser/mappings.json"));
    assert!(packed.contains("geyser/model_engine.json"));
    assert!(packed.contains("geyser/metadata.json"));
}

#[test]
fn craftengine_stub_reports_reserved_phase() {
    let tmp = tempfile::tempdir().unwrap();
    let ce_dir = tmp.path().join("contents/demo/resources");
    std::fs::create_dir_all(&ce_dir).unwrap();
    std::fs::write(tmp.path().join("contents/demo/config.yml"), b"# demo").unwrap();

    let ctx = PackContext::load(tmp.path()).unwrap();
    let report = safir_core::analyzer::analyze(&ctx);
    let finding = report.plugins.iter().find(|p| p.id == "craftengine");
    assert!(
        finding.is_some(),
        "craftengine signature should fire: {:?}",
        report.plugins
    );

    let engine = Engine::default();
    let result = engine.run(&ctx, &safir_integrations::default_registry(), None);
    // Conversion must not crash: unsupported parse degrades to warning.
    let unwrapped = result.unwrap();
    assert!(
        unwrapped
            .diagnostics
            .list()
            .iter()
            .any(|d| d.code == "adapter_parse_failed")
    );
}

#[test]
fn unknown_parent_warns_via_engine() {
    let tmp = tempfile::tempdir().unwrap();
    build_fixture(tmp.path()).unwrap();
    // Add a model whose parent chain cannot resolve anywhere in the pack.
    std::fs::create_dir_all(tmp.path().join("assets/minecraft/models/block")).unwrap();
    std::fs::write(
        tmp.path().join("assets/minecraft/models/block/orphan.json"),
        br#"{ "parent": "totally_unknown", "textures": {} }"#,
    )
    .unwrap();
    let ctx = PackContext::load(tmp.path()).unwrap();
    let engine = Engine::default();
    let report = engine
        .run(&ctx, &safir_integrations::default_registry(), None)
        .unwrap();
    assert!(
        report
            .diagnostics
            .list()
            .iter()
            .any(|d| d.code == "unknown_parent_model")
    );
}

#[test]
fn secondary_adapters_parse_items_models_textures_and_sounds() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("plugins/ItemsAdder");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("ruby.yml"),
        r#"
id: ruby
type: item
material: DIAMOND
model: ruby_model
texture: textures/item/ruby.png
sound: sounds/ruby.ogg
"#,
    )
    .unwrap();
    let ctx = PackContext::load(tmp.path()).unwrap();
    let output = safir_integrations::secondary::ITEMSADDER
        .parse(&ctx)
        .unwrap();
    assert!(output.ir.items.contains_key("itemsadder:ruby"));
    assert!(output.ir.java_models.contains_key("itemsadder:ruby_model"));
    assert!(!output.ir.sounds.is_empty());
}

fn uuid_ok(s: &str) -> bool {
    uuid::Uuid::parse_str(s).is_ok()
}
