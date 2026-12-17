use anyhow::{Context as _, Result};
use std::{fs, io, path::Path};

pub fn register() -> Result<()> {
    let config_dir = crate::account::config_dir().context("No user configuration directory.")?;
    let registration = config_dir.join("autostart_registered");
    let executable = std::env::current_exe()?;
    let path = executable.as_os_str().as_encoded_bytes();
    match fs::read(&registration) {
        Ok(previous) if previous == path => return Ok(()),
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }

    register_for_login(&executable)?;
    crate::config::write_file_atomic(&registration, path)?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn register_for_login(executable: &Path) -> Result<()> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::home_dir().map(|home| home.join(".config")))
        .context("No desktop configuration directory.")?;
    let executable = executable
        .to_str()
        .context("Executable path is not UTF-8.")?;
    // The desktop entry parser unescapes the value before parsing the quoted argument.
    let executable = executable
        .replace('\\', r"\\\\")
        .replace('"', r#"\\""#)
        .replace('`', r"\\`")
        .replace('$', r"\\$")
        .replace('%', "%%")
        .replace('\n', r"\n")
        .replace('\r', r"\r")
        .replace('\t', r"\t");
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=DeepL Basic\nExec=\"{executable}\" --background\nTerminal=false\n"
    );
    crate::config::write_file_atomic(
        &config_home.join("autostart/deepl-basic.desktop"),
        entry.as_bytes(),
    )?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn register_for_login(executable: &Path) -> Result<()> {
    let home = std::env::home_dir().context("No home directory.")?;
    let executable = executable
        .to_str()
        .context("Executable path is not UTF-8.")?;
    anyhow::ensure!(
        !executable.contains("/AppTranslocation/"),
        "Move DeepL Basic.app to Applications before opening it."
    );
    let executable = executable
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\r', "&#13;");
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>com.github.vahdetlol.deepl-basic</string>
    <key>ProgramArguments</key>
    <array>
        <string>{executable}</string>
        <string>--background</string>
    </array>
    <key>LimitLoadToSessionType</key>
    <string>Aqua</string>
    <key>RunAtLoad</key>
    <true/>
</dict>
</plist>
"#
    );
    crate::config::write_file_atomic(
        &home.join("Library/LaunchAgents/com.github.vahdetlol.deepl-basic.plist"),
        plist.as_bytes(),
    )?;
    Ok(())
}

#[cfg(windows)]
fn register_for_login(executable: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::{
        Win32::{
            Foundation::ERROR_SUCCESS,
            System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW},
        },
        w,
    };

    let command: Vec<u16> = "\""
        .encode_utf16()
        .chain(executable.as_os_str().encode_wide())
        .chain("\" --background\0".encode_utf16())
        .collect();
    // The registry API copies the NUL-terminated UTF-16 value from this buffer.
    let result = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            w!("DeepL Basic"),
            REG_SZ,
            command.as_ptr().cast(),
            std::mem::size_of_val(command.as_slice()) as u32,
        )
    };
    if result != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(result as i32).into());
    }
    Ok(())
}
