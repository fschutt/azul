//! The setup steps that are ready made (`run.setup`), by the kind of app: one PHP file each, of a shared part (who sets the site up, and that
//! it happens once) and the part of the app, which calls the app's own functions. The templates and the packager write the file into the
//! app folder.

/// The name of the file in the app folder.
pub static FILE: &str = "azrun-setup.php";

/// The setup step of one kind of app.
#[derive(Debug)]
pub struct Ready {
    /// The PHP file.
    pub text: &'static str,
    /// The names that `setup.json` may have; the only secret is `password`.
    pub values: &'static [&'static str],
}

pub static WORDPRESS: Ready = Ready { text: concat!(include_str!("../setup/shared.php"), include_str!("../setup/wordpress.php")), values: &["title", "admin", "email", "language", "public", "timezone", "theme", "plugins"] };

pub static LARAVEL: Ready = Ready { text: concat!(include_str!("../setup/shared.php"), include_str!("../setup/laravel.php")), values: &["admin", "email", "columns", "seed"] };

/// The words of the command that runs the file.
pub static COMMAND: [&str; 4] = ["php", "-c", "/app/azrun.ini", "/app/azrun-setup.php"];

#[cfg(test)]
#[path = "setups_test.rs"]
mod tests;
