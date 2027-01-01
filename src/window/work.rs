//! Work of other processes the window waits for: converting, starting the wallpaper,
//! looking for updates and getting them.

use super::*;

/// The search for a newer version, and getting it.
#[derive(Default)]
pub(super) struct News {
    pub(super) work: Option<Arc<Work>>,
    pub(super) found: Option<Version>,
    /// The new program is in place; it starts when this window is closed.
    pub(super) ready: bool,
}

/// A running conversion or download.
#[derive(Default)]
pub(super) struct Work {
    pub(super) ended: AtomicBool,
    pub(super) child: Mutex<Option<Child>>,
    /// Left behind by a process that had to end.
    pub(super) part: Option<PathBuf>,
    /// Share done, below 0 if that is not known, and what is being done.
    pub(super) state: Mutex<(f32, String)>,
}

impl Work {
    pub(super) fn cancel(&self) {
        self.ended.store(true, Relaxed);
        if let Some(child) = self.child.lock().ok().as_mut().and_then(|c| c.as_mut()) {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(part) = &self.part {
            let _ = std::fs::remove_file(part);
        }
    }
}

impl App {
    /// Converts what changed, then hands everything to the wallpaper process.
    /// Until the last conversion is done the desktop stays as it is.
    pub(super) fn apply(&mut self) {
        if self.picking.is_some() && self.source().is_some() {
            return self.take_frame();
        }
        if self.apply.is_some() || (self.wall().on && self.source().is_none()) {
            return;
        }
        (self.trouble, self.saved) = (None, None);
        // Unplugged screens come after these.
        let walls = &self.s.walls[..self.screens.len()];
        if walls.iter().all(|w| !w.on) {
            let text = "Every screen is off. Switch one on, or press Quit in the menu of the tray icon to end the wallpaper.";
            self.trouble = Some(text.into());
            return self.show();
        }
        let lacks = |w: &Wall| w.on && w.path.as_os_str().is_empty();
        if let Some(i) = walls.iter().position(lacks) {
            self.now = i;
            self.trouble = Some(format!("Screen {} has no picture yet. Choose one.", i + 1));
            return self.show();
        }
        if self.s.behind {
            // The same on all screens: one frame for all.
            let most = if self.s.same { 1 } else { walls.len() };
            let on = (0..walls.len()).filter(|i| walls[*i].on && self.moves(*i));
            let ask: Vec<usize> = on.take(most).collect();
            if !ask.is_empty() {
                return self.ask_frame(ask);
            }
        }
        self.carry_out();
    }

    /// Everything is chosen.
    pub(super) fn carry_out(&mut self) {
        let walls = &self.s.walls[..self.screens.len()];
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let mut jobs = Vec::new();
        // What Windows gets as its own wallpaper.
        let mut order = vec!["behind".to_string()];
        let mut made = Vec::new();
        for (i, wall) in walls.iter().enumerate() {
            if !wall.on {
                made.push(Made::off());
                order.push("-".into());
                continue;
            }
            let from = self.origin(i);
            let old = self
                .s
                .shown
                .iter()
                .find(|m| m.from == from && m.file.is_file());
            made.push(old.cloned().unwrap_or_else(|| {
                let file = settings::home().join(format!("wall-{}-{stamp}.lpw", i + 1));
                let to = file.to_string_lossy().into_owned();
                let mut args = vec![
                    "convert".to_string(),
                    wall.path.to_string_lossy().into_owned(),
                    to,
                ];
                args.extend(wall.options(self.screens[i]));
                jobs.push((i + 1, args));
                Made { from, file }
            }));
            if self.s.behind {
                let file = settings::home().join(format!("behind-{}-{stamp}.png", i + 1));
                let file = file.to_string_lossy().into_owned();
                let mut args = vec![
                    "convert".to_string(),
                    wall.path.to_string_lossy().into_owned(),
                    file.clone(),
                ];
                args.extend(wall.options(self.screens[i]));
                // The window counts in f32, which may lie just before the picture.
                let at = (wall.frame + 0.001).to_string();
                args.extend(["--dim".into(), self.s.dim.to_string(), "--at".into(), at]);
                jobs.push((i + 1, args));
                order.push(file);
            }
        }
        if !self.s.behind {
            order = vec!["behind".into(), "--back".into()];
        }
        let order = (self.s.behind || behind::kept()).then_some(order);
        settings::keep_off(&mut made, &self.s.walls);
        let work = Arc::new(Work::default());
        if let Ok(mut state) = work.state.lock() {
            state.1 = "Converting".into();
        }
        (self.apply, self.tool) = (Some(work.clone()), 0);
        let (dim, behind, screens) = (self.s.dim, self.s.behind, self.screens.len());
        std::thread::spawn(move || {
            let result = std::fs::create_dir_all(settings::home())
                .map_err(|e| format!("The settings folder cannot be created: {e}"))
                .and_then(|()| convert(&work, &jobs, screens));
            later(move |app| app.converted(result, made, (dim, behind), order, work));
        });
        self.show();
    }

    pub(super) fn converted(
        &mut self,
        result: std::result::Result<(), String>,
        made: Vec<Made>,
        (dim, behind): (u32, bool),
        order: Option<Vec<String>>,
        work: Arc<Work>,
    ) {
        if work.ended.load(Relaxed) || result.is_err() {
            self.apply = None;
            self.motion.wait = None;
            self.trouble = result.err().filter(|_| !work.ended.load(Relaxed));
            settings::clean(&self.s);
            return self.show();
        }
        let before = (std::mem::replace(&mut self.s.shown, made), self.s.shown_dim);
        self.s.shown_dim = dim;
        if let Err(e) = self.s.save() {
            (self.s.shown, self.s.shown_dim) = before;
            self.apply = None;
            self.motion.wait = None;
            self.trouble = Some(format!("The settings cannot be saved: {e}"));
            return self.show();
        }
        if let Ok(mut state) = work.state.lock() {
            *state = (1.0, "Putting it on the desktop".into());
        }
        std::thread::spawn(move || {
            // Lettermural first: it hides the change below it.
            let result = start();
            let below = order.map_or(Ok(()), |order| {
                let order: Vec<&str> = order.iter().map(String::as_str).collect();
                ask(&work, &order, |_| {})
            });
            later(move |app| {
                app.apply = None;
                let mut result = result;
                match below {
                    Ok(()) => {
                        app.s.shown_behind = behind;
                        if let Err(e) = app.s.save() {
                            result = Err(format!("The settings cannot be saved: {e}"));
                        }
                    }
                    Err(e) => result = result.and(Err(e)),
                }
                if let Err(e) = result {
                    app.motion.wait = None;
                    app.trouble = Some(e);
                }
                settings::clean(&app.s);
                app.show();
            });
        });
        self.show();
    }

    /// Saves what the preview shows now as a PNG in the size of the screen. The
    /// desktop stays as it is.
    pub(super) fn save(&mut self) {
        let Some((mut args, options)) = self.still() else {
            return;
        };
        let name = self.wall().path.file_stem().unwrap_or_default();
        let name = format!("{} Lettermural.png", name.to_string_lossy());
        let from = self.origin(self.now);
        choose_file(Some(name), move |app, to| {
            if app.apply.is_some() {
                return;
            }
            args.push(to.to_string_lossy().into());
            args.extend(options);
            app.save_to(&to, args, from);
        });
    }

    /// The order for a PNG of what the preview shows now: what comes before its
    /// name, and what comes after it.
    fn still(&self) -> Option<(Vec<String>, Vec<String>)> {
        let ui = self.ui.upgrade()?;
        if self.apply.is_some() || !self.wall().on || self.source().is_none() {
            return None;
        }
        let wall = self.wall();
        let args = vec!["convert".to_string(), wall.path.to_string_lossy().into()];
        let mut options = wall.options(self.screen());
        if self.section().1 > 0.0 {
            // The window counts in f32, which may lie just before the picture.
            let at = f64::from(ui.get_at()) + 0.001;
            options.extend(["--at".into(), at.to_string()]);
        }
        Some((args, options))
    }

    /// Puts what the preview shows now on the lock screen of Windows.
    pub(super) fn lock(&mut self) {
        let Some((mut args, options)) = self.still() else {
            return;
        };
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        // A new name each time, as Windows may take the same name for the same picture.
        let to = settings::home().join(format!("lock-{stamp}.png"));
        if let Err(e) = std::fs::create_dir_all(settings::home()) {
            self.trouble = Some(format!("The settings folder cannot be created: {e}"));
            return self.show();
        }
        let file = to.to_string_lossy().into_owned();
        args.push(file.clone());
        args.extend(options);
        let orders = vec![args, vec!["lock".into(), file]];
        let text = "This is on your lock screen.".into();
        self.make(
            &to,
            orders,
            "Setting the lock screen",
            text,
            self.origin(self.now),
        );
    }

    /// Puts the lock screen picture back that was there before.
    pub(super) fn unlock(&mut self) {
        if self.apply.is_some() {
            return;
        }
        let orders = vec![vec!["lock".into(), "--back".into()]];
        let text = "The lock screen has its old picture again.".into();
        let none = settings::home().join("lock-none.png");
        self.make(
            &none,
            orders,
            "Putting the old picture back",
            text,
            self.origin(self.now),
        );
    }

    fn save_to(&mut self, to: &Path, args: Vec<String>, from: String) {
        self.trouble = None;
        if !to
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            self.trouble = Some("Choose a name that ends in .png.".into());
            return self.show();
        }
        let name = to.file_name().unwrap_or_default().to_string_lossy();
        let text = format!("Saved as {name}.");
        self.make(to, vec![args], "Saving the picture", text, from);
    }

    /// Carries out orders for a PNG one after the other, then says `text`.
    fn make(
        &mut self,
        to: &Path,
        orders: Vec<Vec<String>>,
        doing: &str,
        text: String,
        from: String,
    ) {
        (self.trouble, self.tool) = (None, 0);
        let work = Arc::new(Work {
            part: Some(format!("{}.part", to.display()).into()),
            state: Mutex::new((-1.0, doing.into())),
            ..Default::default()
        });
        self.apply = Some(work.clone());
        std::thread::spawn(move || {
            let result = orders.iter().try_for_each(|order| {
                // Cancelled in between: the next one is not started.
                if work.ended.load(Relaxed) {
                    return Err(String::new());
                }
                let args: Vec<&str> = order.iter().map(String::as_str).collect();
                ask(&work, &args, |_| {})
            });
            later(move |app| {
                app.apply = None;
                app.lock_kept = lock::kept();
                if result.is_err() {
                    app.motion.wait = None;
                }
                match result {
                    Ok(()) => app.saved = Some((from, text)),
                    Err(_) if work.ended.load(Relaxed) => {}
                    Err(e) => {
                        // Ended by a crash: what it left goes too.
                        work.cancel();
                        app.trouble = Some(e);
                    }
                }
                app.show();
            });
        });
        self.show();
    }

    pub(super) fn tell(&self, text: &str, bad: bool) {
        let Some(ui) = self.ui.upgrade() else { return };
        let found = self.news.found;
        ui.set_news(if self.news.work.is_some() {
            1
        } else {
            i32::from(found.is_some()) * 2
        });
        ui.set_news_version(found.map(update::name).unwrap_or_default().into());
        ui.set_news_text(text.into());
        ui.set_news_bad(bad);
    }

    /// The button: looks for a newer version, gets the one it found, or cancels.
    pub(super) fn update(&mut self) {
        if let Some(work) = self.news.work.take() {
            work.cancel();
            return self.tell("", false);
        }
        let work = Arc::new(Work::default());
        self.news.work = Some(work.clone());
        let Some(new) = self.news.found else {
            self.tell("Asking GitHub…", false);
            std::thread::spawn(move || {
                let mut found = None;
                let result = ask(&work, &["update", "check"], |line| {
                    found = line.strip_prefix("latest ").and_then(update::version);
                });
                later(move |app| app.checked(result, found, &work));
            });
            return;
        };
        self.tell("Downloading…", false);
        std::thread::spawn(move || {
            let result = ask(&work, &["update", "get", &update::name(new)], |line| {
                let (work, text) = (work.clone(), format!("Downloading, {line}"));
                if line.ends_with('%') {
                    later(move |app| {
                        if app.works_on(&work) {
                            app.tell(&text, false);
                        }
                    });
                }
            });
            later(move |app| app.fetched(result, &work));
        });
    }

    /// Not cancelled since.
    pub(super) fn works_on(&self, work: &Arc<Work>) -> bool {
        let now = self.news.work.as_ref();
        now.is_some_and(|w| Arc::ptr_eq(w, work))
    }

    pub(super) fn checked(
        &mut self,
        result: std::result::Result<(), String>,
        found: Option<Version>,
        work: &Arc<Work>,
    ) {
        if !self.works_on(work) {
            return;
        }
        self.news.work = None;
        self.news.found = found.filter(|v| update::is_newer(*v));
        match (result, self.news.found) {
            (Err(e), _) => self.tell(&e, true),
            (_, None) => self.tell("You have the newest version.", false),
            _ => self.tell(
                "A newer version is there. The window and the wallpaper start again with it, your settings stay.",
                false,
            ),
        }
    }

    pub(super) fn fetched(&mut self, result: std::result::Result<(), String>, work: &Arc<Work>) {
        if !self.works_on(work) {
            return;
        }
        self.news.work = None;
        // Started while it was downloading: that goes first.
        if result.is_ok() && self.apply.is_some() {
            return self.tell("Press Update again when converting is done.", false);
        }
        let result = result.and_then(|()| {
            std::env::current_exe()
                .and_then(|program| update::swap(&program))
                .map_err(|e| format!("The program cannot be replaced, nothing was changed: {e}"))
        });
        if let Err(e) = result {
            return self.tell(&e, true);
        }
        self.news.ready = true;
        let _ = slint::quit_event_loop();
    }
}

/// Runs this program for something and hands over what it says, line by line.
fn ask(work: &Work, args: &[&str], mut hear: impl FnMut(&str)) -> std::result::Result<(), String> {
    let mut child = program(args)
        .and_then(|mut c| c.spawn())
        .map_err(|e| e.to_string())?;
    let (out, errors) = (child.stdout.take(), child.stderr.take());
    if let Ok(mut c) = work.child.lock() {
        *c = Some(child);
    }
    // Cancelled before there was something to end.
    if work.ended.load(Relaxed) {
        work.cancel();
    }
    let lines = out.into_iter().flat_map(|o| BufReader::new(o).lines());
    lines.map_while(|l| l.ok()).for_each(|line| hear(&line));
    let text = reason(errors);
    let child = work.child.lock().ok().and_then(|mut c| c.take());
    let good = child.is_some_and(|mut c| c.wait().is_ok_and(|s| s.success()));
    if good { Ok(()) } else { Err(text) }
}

fn convert(
    work: &Arc<Work>,
    jobs: &[(usize, Vec<String>)],
    screens: usize,
) -> std::result::Result<(), String> {
    for (n, (screen, args)) in jobs.iter().enumerate() {
        let say = |percent: f32| {
            if let Ok(mut state) = work.state.lock() {
                let which = if screens > 1 {
                    format!(" for screen {screen}")
                } else {
                    String::new()
                };
                *state = (
                    (n as f32 + percent / 100.0) / jobs.len() as f32,
                    format!("Converting{which}"),
                );
            }
        };
        say(0.0);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let result = ask(work, &args, |line| {
            if let Some(percent) = line.strip_suffix(" %").and_then(|p| p.parse().ok()) {
                say(percent);
            }
        });
        if work.ended.load(Relaxed) {
            return Ok(());
        }
        result?;
    }
    Ok(())
}

/// Starts the wallpaper process and waits until it draws.
pub(super) fn start() -> std::result::Result<(), String> {
    let mut child = program(&["start"])
        .and_then(|mut c| c.spawn())
        .map_err(|e| e.to_string())?;
    let (out, errors) = (child.stdout.take(), child.stderr.take());
    let mut lines = out
        .into_iter()
        .flat_map(|o| BufReader::new(o).lines())
        .map_while(|l| l.ok());
    match lines.find(|l| l.starts_with("ready") || l.starts_with("not ready")) {
        Some(line) if line.starts_with("ready") => Ok(()),
        Some(line) => Err(format!(
            "The wallpaper cannot be shown yet, it keeps trying. {line}"
        )),
        None => Err(reason(errors)),
    }
}
