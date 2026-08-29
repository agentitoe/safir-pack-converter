//! Safir Pack Converter CLI — automation commands and interactive TUI.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use safir_core::engine::{ConversionOptions, Engine, QualityProfile};
use safir_core::{PackContext, init_logging};

#[derive(Parser)]
#[command(name = "safir", version, about, arg_required_else_help = true)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    Analyze {
        input: PathBuf,
        #[arg(long)]
        json: bool,
        #[arg(short, long)]
        verbose: bool,
    },
    Convert {
        input: PathBuf,
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[arg(long)]
        quality: Option<QualityProfile>,
        #[arg(long = "geyser", default_value_t = true)]
        geyser: bool,
        #[arg(long = "plugin")]
        plugins: Vec<String>,
        #[arg(short, long)]
        verbose: bool,
    },
    Validate {
        input: PathBuf,
        #[arg(short, long)]
        verbose: bool,
    },
    Inspect {
        input: PathBuf,
        #[arg(short, long)]
        verbose: bool,
    },
    CacheClear,
    Version,
}

fn main() -> anyhow::Result<()> {
    if std::env::args_os().len() == 1 {
        return tui::run();
    }
    let cli = Cli::parse();
    match &cli.command {
        Commands::CacheClear => {
            if let Some(cache) = safir_core::cache::Cache::default_location() {
                cache.clear()?;
                println!("Cache cleared: {}", cache.root().display());
            }
            Ok(())
        }
        Commands::Version => {
            print_version();
            Ok(())
        }
        other => {
            init_logging(verbose_of(other));
            run(other)
        }
    }
}
fn verbose_of(command: &Commands) -> bool {
    match command {
        Commands::Analyze { verbose, .. }
        | Commands::Convert { verbose, .. }
        | Commands::Validate { verbose, .. }
        | Commands::Inspect { verbose, .. } => *verbose,
        _ => false,
    }
}
fn print_version() {
    println!(
        "safir-pack-converter v{} (core v0.1.0, integrations v0.1.0)",
        env!("CARGO_PKG_VERSION")
    );
}
fn run(command: &Commands) -> anyhow::Result<()> {
    match command {
        Commands::Analyze { input, json, .. } => analyze(input, *json),
        Commands::Convert {
            input,
            output,
            quality,
            geyser,
            plugins,
            ..
        } => convert(input, output.clone(), *quality, *geyser, plugins),
        Commands::Validate { input, .. } => validate(input),
        Commands::Inspect { input, .. } => inspect(input),
        _ => Ok(()),
    }
}
fn open(input: &PathBuf) -> anyhow::Result<PackContext> {
    let ctx = PackContext::load(input)?;
    tracing::info!(files = ctx.len(), origin = %ctx.origin(), "pack loaded");
    Ok(ctx)
}
fn registry_for(plugins: &[String]) -> Vec<Box<dyn safir_core::engine::ResourcePackAdapter>> {
    let all = safir_integrations::default_registry();
    if plugins.is_empty() {
        all
    } else {
        all.into_iter()
            .filter(|a| plugins.iter().any(|p| p == a.id()))
            .collect()
    }
}
fn analyze(input: &PathBuf, json: bool) -> anyhow::Result<()> {
    let ctx = open(input)?;
    let report = safir_core::analyzer::analyze(&ctx);
    if json {
        println!("{}", report.to_json()?);
    } else {
        println!("Pack analysis of {}\n", ctx.origin());
        let c = &report.counts;
        println!(
            "Assets: {} textures · {} models · {} animations · {} sounds · {} fonts · {} glyphs · {} geometries",
            c.textures, c.models, c.animations, c.sounds, c.fonts, c.glyphs, c.geo_models
        );
        for finding in &report.plugins {
            println!("Detected: {} ({:?})", finding.name, finding.confidence);
        }
        for diagnostic in report.diagnostics.list() {
            println!("  {diagnostic}");
        }
    }
    Ok(())
}
fn convert(
    input: &PathBuf,
    output: Option<PathBuf>,
    quality: Option<QualityProfile>,
    geyser: bool,
    plugins: &[String],
) -> anyhow::Result<()> {
    let ctx = open(input)?;
    let engine = Engine::new(ConversionOptions {
        output,
        quality: quality.unwrap_or_default(),
        geyser,
        cache: true,
        ..Default::default()
    });
    let registry = registry_for(plugins);
    let progress = |event: &safir_core::engine::ProgressEvent| {
        println!(
            "[{:>2}%] stage={:?} processed={}/{}",
            event.percent, event.stage, event.processed, event.total
        )
    };
    let report = engine.run(&ctx, &registry, Some(&progress))?;
    println!(
        "\nConversion completed · {} assets · {} warnings · {}",
        report.assets_converted,
        report.warnings,
        report.validation.summary()
    );
    if let Some(path) = report.output_path {
        println!("Output: {}", path.display());
    }
    Ok(())
}
fn validate(input: &PathBuf) -> anyhow::Result<()> {
    let ctx = open(input)?;
    let files: Vec<_> = ctx.iter().collect();
    let report = safir_core::validator::validate_files(
        files.iter().map(|f| (f.path.as_str(), f.bytes.as_slice())),
    );
    println!("{}", report.summary());
    for issue in report.issues.iter().take(40) {
        println!("  [{:?}] {}: {}", issue.severity, issue.file, issue.message);
    }
    if report.passed() {
        Ok(())
    } else {
        Err(anyhow::anyhow!("validation failed"))
    }
}
fn inspect(input: &PathBuf) -> anyhow::Result<()> {
    let ctx = open(input)?;
    let mut groups = std::collections::BTreeMap::new();
    for file in ctx.iter() {
        *groups
            .entry(file.path.split('/').next().unwrap_or("(root)").to_string())
            .or_insert(0usize) += 1;
    }
    for (folder, count) in groups {
        println!("{count:>8}  {folder}/");
    }
    println!("{:>8}  TOTAL", ctx.len());
    Ok(())
}

mod tui; /* TUI implementation lives in tui.rs. */
