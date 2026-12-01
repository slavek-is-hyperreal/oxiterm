//! `oxiterm-gui --connect ws://host:port [--page demos/counter.thtml]`
//!
//! Opens a window (never fullscreen) and paints the server's display-list stream. Run it under a
//! display you own: in tests and CI that is Xvfb (`xvfb-run`, `--x11`).

use std::path::PathBuf;
use std::time::Duration;

use oxiterm_gui::app::{self, Options};

const USAGE: &str = "usage: oxiterm-gui --connect ws://HOST:PORT[/ws] | wss://... [--page PATH] [--size WxH] [--x11] [--report FILE] [--exit-after-ms N]";

fn parse() -> Result<Options, String> {
    let mut o = Options { connect: String::new(), page: None, size: (900, 560), x11: false, report: None, exit_after: None };
    let mut a = std::env::args().skip(1);
    while let Some(k) = a.next() {
        let mut val = |name: &str| a.next().ok_or_else(|| format!("{name} needs a value"));
        match k.as_str() {
            "--connect" => o.connect = val("--connect")?,
            "--page" => o.page = Some(val("--page")?),
            "--size" => {
                let v = val("--size")?;
                let (w, h) = v.split_once('x').ok_or("--size is WxH")?;
                o.size = (w.parse().map_err(|_| "bad width")?, h.parse().map_err(|_| "bad height")?);
            }
            "--x11" => o.x11 = true,
            "--report" => o.report = Some(PathBuf::from(val("--report")?)),
            "--exit-after-ms" => {
                o.exit_after = Some(Duration::from_millis(val("--exit-after-ms")?.parse().map_err(|_| "bad ms")?));
            }
            "-h" | "--help" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    if o.connect.is_empty() {
        return Err(USAGE.into());
    }
    Ok(o)
}

fn main() {
    match parse() {
        Ok(o) => std::process::exit(app::run(o)),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
}
