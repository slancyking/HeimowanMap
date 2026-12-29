use cg_maze_auth::Credential;
use ed25519_dalek::SigningKey;
use std::{env, fs::OpenOptions, io::Write, path::Path};

fn fresh() -> Result<SigningKey, &'static str> {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).map_err(|_| "OS randomness unavailable")?;
    Ok(SigningKey::from_bytes(&seed))
}

fn parse_seed(value: &str) -> Result<SigningKey, &'static str> {
    let mut seed = [0; 32];
    hex::decode_to_slice(value.trim(), &mut seed)
        .map_err(|_| "MAZE_SIGNING_KEY must be a 64-digit hex Ed25519 seed")?;
    Ok(SigningKey::from_bytes(&seed))
}

fn print_public(root: &SigningKey) {
    println!(
        "MAZE_VERIFYING_KEY={}",
        hex::encode(root.verifying_key().as_bytes())
    );
}

fn keygen(path: &Path) -> Result<(), &'static str> {
    if path.extension().and_then(|s| s.to_str()) != Some("key") {
        return Err("Choose a new .key file outside the repository");
    }
    let root = fresh()?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|_| "Cannot create key file (never overwrites)")?;
    file.write_all(hex::encode(root.as_bytes()).as_bytes())
        .map_err(|_| "Failed to write key file")?;
    print_public(&root);
    Ok(())
}

fn main() -> Result<(), &'static str> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [cmd, path] if cmd == "keygen" => keygen(Path::new(path)),
        [cmd, path] if cmd == "public" => {
            let seed = std::fs::read_to_string(path).map_err(|_| "Cannot read key file")?;
            print_public(&parse_seed(&seed)?);
            Ok(())
        }
        [cmd] if cmd == "issue" => {
            let value = env::var("MAZE_SIGNING_KEY").unwrap_or_default();
            let root = parse_seed(&value)?;
            let build = fresh()?;
            println!("{}", cg_maze_auth::issue(&root, &build));
            Ok(())
        }
        [cmd] if cmd == "check" => {
            let value = env::var("HEIMOWAN_MAZE_CREDENTIAL").unwrap_or_default();
            let credential = Credential::parse(&value)
                .ok_or("Missing or invalid release credential for this version")?;
            println!("Maze build public key: {}", credential.public_key());
            Ok(())
        }
        _ => Err("Usage: maze-signer keygen PATH.key | public PATH.key | issue | check"),
    }
}
