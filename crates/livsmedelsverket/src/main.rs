//! Fetches Livsmedelsverket's food database from its API and writes the
//! snapshot CSV that `recipe-db` loads. Run by hand with `just fetch-foods`.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use anyhow::{Context as _, bail};
use recipe_db::Snapshot;
use recipe_livsmedelsverket::{Language, foods, list_url, nutrients, nutrients_url, snapshot};

/// The pause before each request, to go easy on the API.
const PAUSE: Duration = Duration::from_millis(100);

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let (Some(path), None) = (args.next(), args.next()) else {
        bail!("usage: recipe-livsmedelsverket <snapshot.csv>");
    };
    let path = PathBuf::from(path);

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into();

    eprintln!("fetching the food lists");
    let swedish =
        get(&agent, &list_url(Language::Swedish)).context("cannot fetch the Swedish food list")?;
    let english =
        get(&agent, &list_url(Language::English)).context("cannot fetch the English food list")?;
    let foods = foods(&swedish, &english)?;

    let total = foods.len();
    eprintln!("fetching the nutrients of {total} foods");
    let mut fetched = Vec::with_capacity(total);
    for (index, food) in foods.into_iter().enumerate() {
        let json = get(&agent, &nutrients_url(food.number))
            .with_context(|| format!("cannot fetch the nutrients of food {}", food.number))?;
        let values = nutrients(food.number, &json)?;
        fetched.push((food, values));

        let done = index + 1;
        if done % 100 == 0 || done == total {
            eprintln!("{done}/{total} foods");
        }
    }

    let snapshot = snapshot(fetched)?;
    write(&path, &snapshot)?;
    eprintln!(
        "wrote {} foods, version {}, to {}",
        snapshot.rows().len(),
        snapshot.version(),
        path.display()
    );
    Ok(())
}

/// Fetches `url` as text after a short pause. Any status other than 2xx is
/// an error.
fn get(agent: &ureq::Agent, url: &str) -> anyhow::Result<String> {
    thread::sleep(PAUSE);
    let body = agent
        .get(url)
        .call()
        .with_context(|| format!("GET {url} failed"))?
        .body_mut()
        .read_to_string()
        .with_context(|| format!("cannot read the response of GET {url}"))?;
    Ok(body)
}

/// Writes the snapshot to a temporary file next to `path` and renames it, so
/// a failed run never leaves a half-written snapshot.
fn write(path: &Path, snapshot: &Snapshot) -> anyhow::Result<()> {
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    }

    let mut temporary = OsString::from(path);
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);

    let mut writer = csv::Writer::from_path(&temporary)
        .with_context(|| format!("cannot create {}", temporary.display()))?;
    for row in snapshot.rows() {
        writer
            .serialize(row)
            .with_context(|| format!("cannot write {}", temporary.display()))?;
    }
    writer
        .flush()
        .with_context(|| format!("cannot write {}", temporary.display()))?;
    drop(writer);

    fs::rename(&temporary, path).with_context(|| {
        format!(
            "cannot rename {} to {}",
            temporary.display(),
            path.display()
        )
    })
}
