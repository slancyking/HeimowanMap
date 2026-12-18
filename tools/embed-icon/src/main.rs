use editpe::Image;
use std::env;
use std::error::Error;
use std::fs::File;
use std::path::PathBuf;

fn main() {
    if let Err(error) = run() {
        eprintln!("embed-icon: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut arguments = env::args_os().skip(1);
    let executable = PathBuf::from(arguments.next().ok_or("missing executable path")?);
    let icon = PathBuf::from(arguments.next().ok_or("missing PNG icon path")?);
    if arguments.next().is_some() {
        return Err("usage: embed-icon <executable> <icon.png>".into());
    }

    let mut image = Image::parse_file(&executable)?;
    let mut resources = image.resource_directory().cloned().unwrap_or_default();
    resources.remove_main_icon()?;
    let mut icon_file = File::open(&icon)?;
    resources.set_main_icon_reader(&mut icon_file)?;
    image.set_resource_directory(resources)?;
    image.write_file(&executable)?;

    let verified = Image::parse_file(&executable)?;
    let has_icon = verified
        .resource_directory()
        .is_some_and(|resources| resources.get_main_icon().is_ok_and(|icon| icon.is_some()));
    if !has_icon {
        return Err("icon verification failed after updating executable".into());
    }

    println!("Embedded application icon into {}", executable.display());
    Ok(())
}
