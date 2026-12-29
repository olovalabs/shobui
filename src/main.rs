mod assets;
mod bundle;
mod js_view;
mod layout;
mod layout_style;
mod mount;
mod native;
mod quickjs;
mod virtual_list;

use std::{error::Error, io, path::PathBuf};

use bundle::{Bundle, MANIFEST};
use js_view::JsView;

fn main() -> Result<(), Box<dyn Error>> {
    let bundle = match std::env::args_os().nth(1) {
        Some(path) => PathBuf::from(path),
        None => {
            let adjacent = std::env::current_exe()?.with_file_name("ui");
            if adjacent.join(MANIFEST).is_file() {
                adjacent
            } else {
                PathBuf::from("ui/dist")
            }
        }
    };
    let (bundle, entry) = Bundle::open(&bundle)
        .and_then(|files| files.entry().map(|entry| (files, entry)))
        .map_err(|err| {
            io::Error::new(
                err.kind(),
                format!(
                    "{}: {err}. Build the UI with `npm --prefix ui run build`.",
                    bundle.display()
                ),
            )
        })?;
    shobui::run("Shobui - Hello World", JsView::load(bundle, entry)?)
}
