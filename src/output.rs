pub struct Ui {
    pub json: bool,
    pub quiet: bool,
    pub debug: bool,
    pub verbose: u8,
    pub color: bool,
}

impl Ui {
    pub fn new(json: bool, quiet: bool, debug: bool, verbose: u8, no_color: bool) -> Self {
        let color = !no_color && std::env::var_os("NO_COLOR").is_none();
        Self {
            json,
            quiet,
            debug,
            verbose,
            color,
        }
    }

    fn paint(&self, code: &str, text: &str) -> String {
        if self.color {
            format!("\x1b[{}m{}\x1b[0m", code, text)
        } else {
            text.to_string()
        }
    }

    pub fn info(&self, msg: &str) {
        if !self.quiet && !self.json {
            eprintln!("{} {}", self.paint("0;34", "[*]"), msg);
        }
    }

    pub fn ok(&self, msg: &str) {
        if !self.quiet && !self.json {
            eprintln!("{} {}", self.paint("0;32", "[+]"), msg);
        }
    }

    pub fn warn(&self, msg: &str) {
        if !self.quiet && !self.json {
            eprintln!("{} {}", self.paint("1;33", "[!]"), msg);
        }
    }

    pub fn debug(&self, msg: &str) {
        if (self.debug || self.verbose > 0) && !self.json {
            eprintln!("{} {}", self.paint("0;90", "[D]"), msg);
        }
    }

    pub fn plain(&self, msg: &str) {
        if !self.json {
            println!("{}", msg);
        }
    }
}
