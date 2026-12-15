//! `index-crawler full|refresh|rollup|pubkey`.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use index_format::SigningKey;

use index_crawler::options::{
    Mode, Options, DEFAULT_MAX_ENTRIES, DEFAULT_MIN_INTERVAL_MS, DEFAULT_MIN_PERCENT,
    DEFAULT_OVERLAP_SECS, DEFAULT_PAGE_SIZE, DEFAULT_QUERY, DEFAULT_ROLLUP_AFTER,
    DEFAULT_SCRAPE_URL, DEFAULT_SORT_BUDGET, DEFAULT_USER_AGENT,
};
use index_crawler::{public_hex, run, Hooks, ReqwestTransport, SystemClock};

#[derive(Parser)]
#[command(
    name = "index-crawler",
    version,
    about = "Crawl the Internet Archive scrape API into an index-server data directory"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Acquire a separate unsigned full metadata snapshot.
    Library(LibraryArgs),
    /// Upload the installed library snapshot to a blob door and print its bundle hash.
    LibraryArchive {
        #[arg(long)]
        library: PathBuf,
        #[arg(long)]
        blob_door: String,
    },
    /// Restore a library snapshot from a blob door into a clean directory.
    LibraryRestore {
        #[arg(long)]
        library: PathBuf,
        #[arg(long)]
        blob_door: String,
        /// Bundle hash printed by `library-archive`.
        #[arg(long)]
        bundle: String,
    },
    /// Scrape a query and publish a new base.
    Full(RunArgs),
    /// Scrape items changed since the watermark and publish upserts.
    Refresh(RunArgs),
    /// Compact the delta suffix into fresh segments.
    Rollup(RunArgs),
    /// Print the publisher public key that `index-server serve --publisher-key` takes.
    Pubkey {
        /// File of exactly 32 raw key bytes. Overrides INDEX_SIGNING_KEY_FILE.
        #[arg(long)]
        signing_key: Option<PathBuf>,
    },
}

#[derive(Args)]
struct LibraryArgs {
    #[arg(long)]
    library: PathBuf,
    #[arg(long, default_value = DEFAULT_QUERY)]
    query: String,
    #[arg(long, default_value = DEFAULT_SCRAPE_URL)]
    scrape_url: String,
    #[arg(long)]
    prose: bool,
    #[arg(long, default_value_t = DEFAULT_PAGE_SIZE)]
    page_size: u32,
    #[arg(long, default_value_t = 67108864)]
    response_limit: u64,
    #[arg(long, default_value_t = DEFAULT_MIN_INTERVAL_MS)]
    min_interval_ms: u64,
    #[arg(long, default_value = DEFAULT_USER_AGENT)]
    user_agent: String,
    #[arg(long)]
    replace: bool,
    #[arg(long)]
    allow_shrink: bool,
    #[arg(long, default_value_t = DEFAULT_MIN_PERCENT)]
    min_percent: u32,
    /// After a completed sweep, archive the snapshot to this blob door.
    #[arg(long)]
    blob_door: Option<String>,
}

#[derive(Args)]
struct RunArgs {
    #[arg(long)]
    data: PathBuf,
    #[arg(long)]
    state: PathBuf,
    /// File of exactly 32 raw key bytes. Overrides INDEX_SIGNING_KEY_FILE.
    #[arg(long)]
    signing_key: Option<PathBuf>,
    #[arg(long, default_value = DEFAULT_QUERY)]
    query: String,
    #[arg(long, default_value = DEFAULT_SCRAPE_URL)]
    scrape_url: String,
    #[arg(long, default_value_t = DEFAULT_PAGE_SIZE)]
    page_size: u32,
    #[arg(long, default_value_t = DEFAULT_MIN_INTERVAL_MS)]
    min_interval_ms: u64,
    #[arg(long, default_value = DEFAULT_USER_AGENT)]
    user_agent: String,
    /// Sort-run budget in bytes.
    #[arg(long, default_value_t = DEFAULT_SORT_BUDGET)]
    sort_budget: u64,
    #[arg(long, default_value_t = 262_144)]
    chunk_size: u32,
    #[arg(long, default_value_t = DEFAULT_MAX_ENTRIES)]
    max_entries: u32,
    /// Roll up automatically after a refresh once this many delta segments exist. 0 disables it.
    #[arg(long, default_value_t = DEFAULT_ROLLUP_AFTER)]
    rollup_after: u32,
    #[arg(long, default_value_t = DEFAULT_OVERLAP_SECS)]
    overlap_secs: u64,
    /// Refuse a full publish below this percent of the installed record count.
    #[arg(long, default_value_t = DEFAULT_MIN_PERCENT)]
    min_percent: u32,
    /// Publish a full base even when it is below --min-percent.
    #[arg(long)]
    allow_shrink: bool,
    /// Refuse a full publish below this many records when the installed index has no record count.
    #[arg(long)]
    min_records: Option<u64>,
    /// Let full replace the catalog query.
    #[arg(long)]
    replace: bool,
}

fn main() -> ExitCode {
    match real_main() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::from(1)
        }
    }
}

fn real_main() -> Result<ExitCode> {
    let cli = Cli::parse();
    if let Cmd::Library(a) = &cli.cmd {
        use index_crawler::library;
        let opts = library::Options {
            library: a.library.clone(),
            query: a.query.clone(),
            scrape_url: a.scrape_url.clone(),
            prose: a.prose,
            page_size: a.page_size,
            response_limit: a.response_limit,
            min_interval: Duration::from_millis(a.min_interval_ms),
            user_agent: a.user_agent.clone(),
            replace: a.replace,
            allow_shrink: a.allow_shrink,
            min_percent: a.min_percent,
        };
        // Fail on a bad door address before a day-long sweep, not after it.
        let door = a
            .blob_door
            .as_deref()
            .map(index_crawler::archive::Door::new)
            .transpose()?;
        let mut transport = library::Transport::new(opts.response_limit)?;
        let head = library::run(
            &opts,
            &mut transport,
            &mut SystemClock::new(),
            &library::Hooks::default(),
        )?;
        println!(
            "library generation {}: {} rows ({})",
            head.generation, head.rows, head.sha256
        );
        if let Some(door) = &door {
            // The sweep is installed either way; a failed upload is retried with library-archive.
            let done = index_crawler::archive::archive(&a.library, door).context(
                "snapshot installed but not archived; rerun `index-crawler library-archive`",
            )?;
            println!("library bundle {}", done.bundle_b3);
        }
        return Ok(ExitCode::SUCCESS);
    }
    if let Cmd::LibraryArchive { library, blob_door } = &cli.cmd {
        let done = index_crawler::archive::archive(
            library,
            &index_crawler::archive::Door::new(blob_door)?,
        )?;
        println!("library bundle {}", done.bundle_b3);
        return Ok(ExitCode::SUCCESS);
    }
    if let Cmd::LibraryRestore {
        library,
        blob_door,
        bundle,
    } = &cli.cmd
    {
        let head = index_crawler::archive::restore(
            library,
            &index_crawler::archive::Door::new(blob_door)?,
            bundle,
        )?;
        println!(
            "library generation {}: {} rows ({}) restored",
            head.generation, head.rows, head.sha256
        );
        return Ok(ExitCode::SUCCESS);
    }
    if let Cmd::Pubkey { signing_key } = &cli.cmd {
        let key = load_key(signing_key.as_deref())?;
        println!("publisher-key {}", public_hex(&key));
        return Ok(ExitCode::SUCCESS);
    }
    let (mode, args) = match cli.cmd {
        Cmd::Full(args) => (Mode::Full, args),
        Cmd::Refresh(args) => (Mode::Refresh, args),
        Cmd::Rollup(args) => (Mode::Rollup, args),
        Cmd::Library(_) | Cmd::LibraryArchive { .. } | Cmd::LibraryRestore { .. } => {
            unreachable!("library commands returned above")
        }
        Cmd::Pubkey { .. } => unreachable!("pubkey returned above"),
    };
    let key = load_key(args.signing_key.as_deref())?;
    let opts = Options {
        mode,
        data: args.data,
        state: args.state,
        query: args.query,
        scrape_url: args.scrape_url,
        page_size: args.page_size,
        min_interval: Duration::from_millis(args.min_interval_ms),
        user_agent: args.user_agent,
        sort_budget: args.sort_budget,
        chunk_size: args.chunk_size,
        max_entries: args.max_entries,
        rollup_after: args.rollup_after,
        overlap: Duration::from_secs(args.overlap_secs),
        min_percent: args.min_percent,
        allow_shrink: args.allow_shrink,
        replace: args.replace,
        min_records: args.min_records,
    };
    let mut transport = ReqwestTransport::new()?;
    let mut clock = SystemClock::new();
    let mut hooks = Hooks::default();
    let report = run(&opts, &key, &mut transport, &mut clock, &mut hooks)?;
    if report.published {
        println!(
            "published {} records from {} pages (skipped {} without btih, {} bad, {} oversize)",
            report.records,
            report.pages,
            report.skipped_no_btih,
            report.skipped_bad,
            report.skipped_oversize
        );
        println!("publisher-key {}", public_hex(&key));
    } else if mode == Mode::Rollup {
        println!("rollup installed nothing");
    } else {
        println!(
            "installed nothing ({} pages, {} records)",
            report.pages, report.records
        );
    }
    if report.rolled_up {
        println!("rolled up the delta suffix");
    }
    Ok(ExitCode::SUCCESS)
}

fn load_key(flag: Option<&std::path::Path>) -> Result<SigningKey> {
    let from_env = env::var_os("INDEX_SIGNING_KEY_FILE").map(PathBuf::from);
    let path = flag.map(|p| p.to_path_buf()).or(from_env);
    let Some(path) = path else {
        bail!("pass --signing-key or set INDEX_SIGNING_KEY_FILE");
    };
    let bytes =
        fs::read(&path).with_context(|| format!("reading signing key from {}", path.display()))?;
    if bytes.len() != 32 {
        bail!(
            "{} is {} bytes; expected 32 raw key bytes",
            path.display(),
            bytes.len()
        );
    }
    let mut raw = [0u8; 32];
    raw.copy_from_slice(&bytes);
    Ok(SigningKey::from_bytes(&raw))
}
