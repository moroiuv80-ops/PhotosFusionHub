use anyhow::Result;
use clap::{Parser, Subcommand};
use pfh::embed::{Embed, Embedder};
use pfh::indexer::Indexer;
use pfh::store::{Filters, Store};
use pfh::{config, search};
use std::sync::Arc;

#[derive(Parser)]
#[command(name = "pfh", version, about = "PhotosFusionHub — galerie foto cu căutare semantică offline")]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Pornește serverul web (implicit)
    Serve,
    /// Verifică instalarea (model, foldere, ffmpeg, rețea). Cu --full încarcă modelul și măsoară viteza
    Check {
        #[arg(long)]
        full: bool,
        /// (cu --full) compară vectorii cu cei salvați de `--save-vectors` (aceleași poze): măsoară pierderea de fidelitate
        #[arg(long, value_name = "FIȘIER")]
        compare: Option<std::path::PathBuf>,
        /// (cu --full) salvează vectorii testului ca referință
        #[arg(long, value_name = "FIȘIER")]
        save_vectors: Option<std::path::PathBuf>,
    },
    /// Afișează adresa la care pornește aplicația (http sau https, după configurare); o folosesc run.bat și run-portable.bat
    Url,
    /// Operații cu modelul ONNX
    Model {
        #[command(subcommand)]
        cmd: ModelCmd,
    },
    /// Scanează folderele și indexează pozele noi (incremental)
    Scan,
    /// Căutare semantică din linia de comandă
    Search {
        /// textul căutat; poate conține o perioadă („vara 2023”)
        query: Vec<String>,
        #[arg(short, default_value_t = 10)]
        k: usize,
        /// similarity | date-desc | date-asc | title
        #[arg(long, default_value = "similarity")]
        sort: String,
        /// nu interpreta perioade din text
        #[arg(long)]
        no_nl: bool,
    },
}

#[derive(Subcommand)]
enum ModelCmd {
    /// Verifică existența și hash-urile SHA-256 ale fișierelor modelului (vezi MODEL.md)
    Verify,
}

fn main() -> Result<()> {
    let cfg = Arc::new(config::Config::load());
    match Cli::parse().cmd.unwrap_or(Cmd::Serve) {
        Cmd::Check { full, compare, save_vectors } => {
            let code = pfh::check::run(&cfg, full, compare.as_deref(), save_vectors.as_deref())?;
            std::process::exit(code);
        }
        Cmd::Model { cmd: ModelCmd::Verify } => std::process::exit(pfh::model_verify::run(&cfg)?),
        Cmd::Url => {
            println!("{}", cfg.public_url());
            Ok(())
        }
        Cmd::Scan => scan(cfg),
        Cmd::Search { query, k, sort, no_nl } => search_cmd(cfg, &query.join(" "), k, &sort, !no_nl),
        Cmd::Serve => {
            pfh::logbus::persist_to(cfg.data_dir.join("pfh.log"));
            let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
            rt.block_on(pfh::server::run(cfg))
        }
    }
}

fn scan(cfg: Arc<config::Config>) -> Result<()> {
    pfh::logbus::persist_to(cfg.data_dir.join("pfh.log"));
    let store = Arc::new(Store::open(cfg.clone())?);
    let embedder: Arc<dyn Embed> = Arc::new(Embedder::load(&cfg)?);
    let st = Indexer::new(store.clone(), cfg, embedder).run_blocking();
    println!("\nfază: {} · indexate: {} · eșuate: {} · duplicate: {} · mutate: {} · dispărute: {}", st.phase, st.done, st.failed, st.dups, st.moved, st.removed);
    match st.error {
        Some(e) => anyhow::bail!(e),
        None => Ok(()),
    }
}

fn search_cmd(cfg: Arc<config::Config>, q: &str, k: usize, sort: &str, nl: bool) -> Result<()> {
    let store = Store::open(cfg.clone())?;
    let embedder = Embedder::load(&cfg)?;
    let r = search::search_text(&store, &embedder, q, k, sort, nl, Filters { by_name: true, ..Default::default() })?;
    if let Some(p) = &r.parsed {
        println!("perioadă: {} (text pentru model: {:?})", p.label, p.clean);
    }
    println!("{} rezultate în {} ms", r.results.len(), r.ms);
    for c in &r.results {
        println!("{:>7}  {:>6}  {}  {}  [{}]", c.id, c.score.map(|s| format!("{s:.4}")).unwrap_or_default(), c.date, c.name, c.tags.join(", "));
    }
    Ok(())
}
