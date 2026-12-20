use anyhow::{Context, Result};
use arboard::{Clipboard, ImageData};
use chrono::Local;
use directories::UserDirs;
use image::RgbaImage;
use std::borrow::Cow;
use std::fs;
use std::path::PathBuf;

pub struct Exporter;

impl Exporter {
    pub fn copy_to_clipboard(image: &RgbaImage) -> Result<()> {
        #[cfg(target_os = "linux")]
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            match Self::copy_via_wl_copy(image) {
                Ok(()) => {
                    tracing::info!("Image successfully copied to Wayland clipboard via wl-copy");
                    return Ok(());
                }
                Err(e) => {
                    tracing::warn!("wl-copy failed, falling back to arboard: {:#}", e);
                }
            }
        }

        let (width, height) = image.dimensions();
        let bytes = image.as_raw();

        let mut clipboard = Clipboard::new().context("Failed to initialize clipboard")?;
        clipboard
            .set_image(ImageData {
                width: width as usize,
                height: height as usize,
                bytes: Cow::Borrowed(bytes),
            })
            .context("Failed to write image to clipboard")?;

        tracing::info!("Image successfully copied to system clipboard");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn copy_via_wl_copy(image: &RgbaImage) -> Result<()> {
        use std::io::{Cursor, Write};
        use std::process::{Command, Stdio};

        let mut png_bytes = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .context("Failed to encode image as PNG for wl-copy")?;

        let mut child = Command::new("wl-copy")
            .args(["--type", "image/png"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Failed to spawn wl-copy")?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(&png_bytes)
                .context("Failed to write PNG bytes to wl-copy stdin")?;
        }

        let status = child.wait().context("Failed to wait for wl-copy")?;
        if !status.success() {
            anyhow::bail!("wl-copy exited with status {}", status);
        }
        Ok(())
    }

    pub fn auto_save(image: &RgbaImage) -> Result<PathBuf> {
        let save_dir = Self::default_screenshot_dir()?;
        fs::create_dir_all(&save_dir)
            .with_context(|| format!("Failed to create screenshot dir {:?}", save_dir))?;

        let timestamp = Local::now().format("%Y-%m-%d_%H-%M-%S");
        let filename = format!("screenshot_{}.png", timestamp);
        let path = save_dir.join(filename);

        image
            .save(&path)
            .with_context(|| format!("Failed to auto-save screenshot to {:?}", path))?;

        tracing::info!("Screenshot auto-saved to {:?}", path);
        Ok(path)
    }

    #[allow(dead_code)]
    pub fn save_to_file(image: &RgbaImage, target: &std::path::Path) -> Result<()> {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        image
            .save(target)
            .with_context(|| format!("Failed to save screenshot to {:?}", target))?;
        Ok(())
    }

    pub fn default_screenshot_dir() -> Result<PathBuf> {
        if let Some(user_dirs) = UserDirs::new() {
            if let Some(pics) = user_dirs.picture_dir() {
                return Ok(pics.join("Screenshots"));
            }
            return Ok(user_dirs.home_dir().join("Pictures").join("Screenshots"));
        }
        Ok(PathBuf::from("Screenshots"))
    }
}
