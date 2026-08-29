//! Conversion pipeline orchestrator (spec sections 22, 25, 34).
//!
//! The engine never knows about specific plugins: it consumes a slice of
//! [`ResourcePackAdapter`] trait objects and merges their [`ParseOutput`] into
//! the IR before generating Bedrock artifacts.

use serde::{Deserialize, Serialize};

use crate::analyzer::{self, AnalysisReport};
use crate::bedrock::BedrockPackConfig;
use crate::error::{Diagnostics, Result};
use crate::ir::{Bone, SafirIr, resolve_parent_chain};
use crate::pack::PackContext;
use crate::validator;

/// Ordered pipeline stages surfaced to the GUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversionStage {
    /// Reading + analyzing input.
    Analyzing,
    /// Running plugin parsers.
    Parsing,
    /// Building geometry from Java models.
    ConvertingModels,
    /// Texture pipeline.
    ConvertingTextures,
    /// Animation pipeline.
    ConvertingAnimations,
    /// Font/glyph pipeline.
    ConvertingFonts,
    /// Writing Bedrock resources.
    GeneratingBedrock,
    /// Geyser mappings stage.
    GeneratingGeyser,
    /// Optimizer pass.
    Optimizing,
    /// Final validation.
    Validating,
    /// Done.
    Completed,
}

/// Optimization profile (spec section 25).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum QualityProfile {
    /// Byte-for-byte passthrough of everything convertible.
    None,
    /// Only provably-safe reductions (e.g. duplicate file elimination).
    Safe,
    /// Default trade-off.
    #[default]
    Balanced,
    /// Shrink aggressively, accepting larger visual deltas.
    Aggressive,
}

impl std::str::FromStr for QualityProfile {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "safe" => Ok(Self::Safe),
            "balanced" | "" => Ok(Self::Balanced),
            "aggressive" => Ok(Self::Aggressive),
            other => Err(format!(
                "unknown quality '{other}' (none|safe|balanced|aggressive)"
            )),
        }
    }
}

/// Options driving one run.
#[derive(Debug, Clone, Default)]
pub struct ConversionOptions {
    /// Texture and animation settings for this conversion.
    pub animation: crate::animation_pipeline::AnimationOptions,
    /// Output file path (`*.mcpack`). Defaults next to input.
    pub output: Option<std::path::PathBuf>,
    /// Quality profile.
    pub quality: QualityProfile,
    /// Generate Geyser sidecars.
    pub geyser: bool,
    /// Enable local cache.
    pub cache: bool,
}

/// Emitted while a run progresses.
#[derive(Debug, Clone)]
pub struct ProgressEvent {
    /// Current stage.
    pub stage: ConversionStage,
    /// 0..=100 within the whole conversion.
    pub percent: u8,
    /// File being processed when relevant.
    pub current_file: Option<String>,
    /// Assets processed so far in this stage.
    pub processed: usize,
    /// Total assets known for this stage.
    pub total: usize,
}

/// One parsed contribution by an adapter.
#[derive(Debug, Default)]
pub struct ParseOutput {
    /// Asset graph discovered by the adapter.
    pub ir: SafirIr,
}

/// Adapter contract every integration implements (spec section 19).
pub trait ResourcePackAdapter: Send + Sync {
    /// Stable id used by `--plugin` filters.
    fn id(&self) -> &'static str;
    /// Human readable name.
    fn name(&self) -> &'static str;
    /// Decide whether this adapter owns the pack content.
    fn detect(&self, ctx: &PackContext) -> analyzer::PluginFinding;
    /// Convert detected content into IR contributions.
    ///
    /// Per-file problems must land in `diagnostics`; only systemic failures
    /// return `Err`.
    fn parse(&self, ctx: &PackContext) -> Result<ParseOutput>;
}

/// Outcome of one full run.
#[derive(Debug)]
pub struct ConversionReport {
    /// Analyzer output.
    pub analysis: AnalysisReport,
    /// Merged IR stats.
    pub assets_converted: usize,
    /// Warnings raised during the run.
    pub warnings: usize,
    /// Path written, if any.
    pub output_path: Option<std::path::PathBuf>,
    /// Validation outcome for the generated pack.
    pub validation: validator::ValidationReport,
    /// Everything noteworthy collected along the way.
    pub diagnostics: Diagnostics,
    /// Optimization statistics.
    pub optimization: crate::optimizer::OptimizationStats,
    /// Whether a cached output was reused.
    pub cache_hit: bool,
}

/// Orchestrates stages in order and reports progress.
#[derive(Debug, Default)]
pub struct Engine {
    /// Run configuration.
    pub options: ConversionOptions,
}

impl Engine {
    /// Create an engine for the given options.
    #[must_use]
    pub const fn new(options: ConversionOptions) -> Self {
        Self { options }
    }

    fn emit(
        &self,
        sink: Option<&dyn Fn(&ProgressEvent)>,
        stage: ConversionStage,
        percent: u8,
        current_file: Option<String>,
        processed: usize,
        total: usize,
    ) {
        let event = ProgressEvent {
            stage,
            percent,
            current_file,
            processed,
            total,
        };
        tracing::info!(stage=?event.stage, percent=event.percent, "pipeline progress");
        if let Some(cb) = sink {
            cb(&event);
        }
    }

    /// Execute the full pipeline over already-loaded context.
    ///
    /// # Errors
    /// Returns `Err` only for fatal situations (empty pack, write failure).
    /// Individual asset issues are carried inside
    /// [`ConversionReport::diagnostics`].
    pub fn run(
        &self,
        ctx: &PackContext,
        adapters: &[Box<dyn ResourcePackAdapter>],
        progress: Option<&dyn Fn(&ProgressEvent)>,
    ) -> Result<ConversionReport> {
        if ctx.is_empty() {
            return Err(crate::error::SafirError::InputNotReadable(
                "pack contains no files".into(),
            ));
        }
        let diagnostics = Diagnostics::new();

        // -- Stage: Analyzing --------------------------------------------------
        self.emit(progress, ConversionStage::Analyzing, 5, None, 0, 1);
        let analysis = analyzer::analyze(ctx);
        for finding in &analysis.plugins {
            diagnostics.info(
                "analyzer",
                "plugin_detected",
                format!("{} ({:?} confidence)", finding.name, finding.confidence),
            );
        }

        // -- Stage: Parsing -----------------------------------------------------
        self.emit(progress, ConversionStage::Parsing, 15, None, 0, 1);
        let mut ir = SafirIr::default();
        let active: Vec<&Box<dyn ResourcePackAdapter>> = adapters
            .iter()
            .filter(|a| a.id() == "vanilla" || a.detect(ctx).confidence > analyzer::Confidence::Low)
            .collect();
        for adapter in &active {
            tracing::debug!("parsing via {}", adapter.id());
            match adapter.parse(ctx) {
                Ok(output) => {
                    let adapter_diagnostics = if adapter.id() == "vanilla" {
                        Some(output.ir.sounds.clone())
                    } else {
                        None
                    };
                    ir.merge(output.ir);
                    if let Some(sounds) = adapter_diagnostics {
                        for sound in sounds.values() {
                            if sound.files.is_empty() {
                                diagnostics.warn(
                                    "vanilla",
                                    "missing_sound_file",
                                    format!("sound '{}' has no resolvable source", sound.id),
                                );
                            }
                        }
                    }
                }
                Err(e) => diagnostics.warn(adapter.id(), "adapter_parse_failed", format!("{e}")),
            }
        }
        self.emit(
            progress,
            ConversionStage::Parsing,
            30,
            None,
            ir.total_assets(),
            ir.total_assets(),
        );

        // -- Stage: ConvertingModels -------------------------------------------
        self.emit(
            progress,
            ConversionStage::ConvertingModels,
            45,
            None,
            0,
            ir.java_models.len(),
        );
        let converted_models = crate::model_converter::convert_models(&mut ir, &diagnostics);

        // -- Stage: ConvertingTextures -----------------------------------------
        self.emit(
            progress,
            ConversionStage::ConvertingTextures,
            55,
            None,
            0,
            ir.textures.len(),
        );
        let _converted_textures = converted_models;
        let texture_report = crate::texture_pipeline::inspect(ctx, &diagnostics);
        for metadata in texture_report.textures.values() {
            if let Some(texture) = ir
                .textures
                .values_mut()
                .find(|texture| texture.source_path == metadata.path)
            {
                texture.width = Some(metadata.width);
                texture.height = Some(metadata.height);
                texture.has_alpha = Some(metadata.has_alpha);
                if metadata.animation.is_some() || metadata.frame_count > 1 {
                    texture.frames = Some(metadata.animation.clone().unwrap_or(
                        crate::ir::texture::FrameInfo {
                            count: metadata.frame_count,
                            durations_ms: Vec::new(),
                            interpolate: false,
                        },
                    ));
                }
                texture.content_hash = metadata.content_hash.clone();
            }
        }

        // -- Stage: ConvertingAnimations / Fonts -------------------------------
        self.emit(
            progress,
            ConversionStage::ConvertingAnimations,
            60,
            None,
            0,
            ir.animations.len(),
        );
        for animation in ir.animations.values_mut() {
            crate::animation_pipeline::optimize(animation, self.options.animation);
        }
        self.emit(
            progress,
            ConversionStage::ConvertingFonts,
            65,
            None,
            0,
            ir.fonts.len(),
        );

        // -- Stage: GeneratingBedrock ------------------------------------------
        self.emit(progress, ConversionStage::GeneratingBedrock, 75, None, 0, 1);
        let config = BedrockPackConfig::default();
        let mut generated = crate::bedrock::generate(&ir, ctx, &config, &diagnostics)?;

        // -- Stage: GeneratingGeyser --------------------------------------------
        self.emit(progress, ConversionStage::GeneratingGeyser, 85, None, 0, 0);
        if self.options.geyser {
            let geyser = crate::geyser::generate(&ir, ctx)?;
            generated.files.extend(geyser.files);
            diagnostics.info(
                "geyser",
                "resources_generated",
                "Generated offline Geyser sidecar resources.",
            );
        }

        // -- Stage: Optimizing ---------------------------------------------------
        self.emit(progress, ConversionStage::Optimizing, 90, None, 0, 1);
        let (optimized, optimization) =
            crate::optimizer::optimize_with_stats(generated, self.options.quality);

        // -- Stage: Validating ----------------------------------------------------
        self.emit(
            progress,
            ConversionStage::Validating,
            95,
            None,
            0,
            optimized.files.len(),
        );
        let validation = validator::validate_files(
            optimized
                .files
                .iter()
                .map(|(p, b)| (p.as_str(), b.as_slice())),
        );

        // Write to disk --------------------------------------------------------
        let out_path = self.output_path_for(ctx);
        optimized.write_zip(&out_path)?;

        self.emit(
            progress,
            ConversionStage::Completed,
            100,
            Some(out_path.display().to_string()),
            ir.total_assets(),
            ir.total_assets(),
        );
        Ok(ConversionReport {
            analysis,
            assets_converted: ir.total_assets(),
            warnings: diagnostics.warning_count(),
            output_path: Some(out_path),
            validation,
            diagnostics,
            optimization,
            cache_hit: false,
        })
    }

    fn output_path_for(&self, ctx: &PackContext) -> std::path::PathBuf {
        if let Some(path) = &self.options.output {
            return path.clone();
        }
        let origin = ctx.origin();
        let base = match origin {
            crate::pack::PackOrigin::Zip { path } => std::path::PathBuf::from(path),
            crate::pack::PackOrigin::Directory { path } => std::path::PathBuf::from(path),
        };
        base.with_extension("mcpack")
    }
}

/// Build hierarchical geometries from flat Java models that declare elements.
#[allow(dead_code)]
fn convert_models(ir: &mut SafirIr, diagnostics: &Diagnostics) -> usize {
    let ids: Vec<String> = ir.java_models.keys().cloned().collect();
    let mut count = 0usize;
    for id in ids {
        let model = &ir.java_models[&id];
        if model.elements.is_empty() {
            continue;
        }
        let root = resolve_parent_chain(model, &ir.java_models, Some(diagnostics));
        let mut cubes = Vec::new();
        for element in &root.elements {
            let size = [
                (element.to[0] - element.from[0]).abs(),
                (element.to[1] - element.from[1]).abs(),
                (element.to[2] - element.from[2]).abs(),
            ];
            // Java (+x, +z) maps onto Bedrock (-x, -z): mirror horizontal axes.
            let origin = [-element.to[0], element.from[1], -element.to[2]];
            let uv = element
                .faces
                .get("north")
                .and_then(|f| f.uv.map(|u| [u[0], u[1]]));
            cubes.push(crate::ir::model::BoxCube {
                origin,
                size,
                uv,
                face_uvs: Default::default(),
                face_textures: Default::default(),
                rotation: None,
                inflate: None,
            });
        }
        if cubes.is_empty() {
            continue;
        }
        let geometry = crate::ir::GeometryIr {
            id: id.replace(':', "_"),
            description: format!("Safir geometry rebuilt from {id}"),
            texture_width: 64,
            texture_height: 64,
            visible_bounds: [2.0, 2.0],
            bones: vec![Bone {
                name: "root".into(),
                parent: None,
                pivot: [0.0, 0.0, 0.0],
                cubes,
                extra_rotation: None,
                extra_translation: None,
                extra_scale: None,
            }],
            basis: crate::ir::ModelBasis::JavaFlatModel,
            source: model.source.clone(),
        };
        ir.geometries.insert(format!("safir_{id}"), geometry);
        count += 1;
    }
    count
}
