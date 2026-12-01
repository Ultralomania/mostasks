mod app;
mod battery;
mod input;
mod model;
mod radio;
mod sound;
mod ui;
mod ytdlp;

use std::time::Duration;

use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyEventKind};

use app::App;

fn main() -> Result<()> {
    if std::env::args().any(|a| a == "-h" || a == "--help") {
        println!("mostasks — tasks + pomodoro in your terminal\n");
        println!("Data file: {}", model::data_path().display());
        println!("Set MOSTASKS_DATA to use a different file. Keys are shown at the bottom of the screen.");
        return Ok(());
    }

    let path = model::data_path();
    let data = match model::Data::load(&path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("mostasks: could not load data: {e:#}");
            eprintln!("Refusing to start so your data is not overwritten.");
            std::process::exit(1);
        }
    };

    let mut app = App::new(data, path);
    let mut terminal = ratatui::init();
    let res = run(&mut terminal, &mut app);
    app.shutdown();
    ratatui::restore();
    res
}

fn run(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> Result<()> {
    while !app.quit {
        app.tick();
        terminal.draw(|f| ui::draw(f, app))?;
        if event::poll(Duration::from_millis(200))? {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => app.on_key(key),
                _ => {}
            }
        }
    }
    Ok(())
}
