"""Adds traces to the watcher, for the "Repeat" runs only."""
import sys, pathlib
root = pathlib.Path(sys.argv[1]) / "crates/windows/src"
def edit(name, pairs):
    p = root / name; s = p.read_text(encoding="utf-8")
    for a, b in pairs:
        assert s.count(a) == 1, (name, s.count(a), a)
        s = s.replace(a, b)
    p.write_text(s, encoding="utf-8", newline="\n")
edit("system.rs", [("pub fn end_undo_step() {", '''pub fn trace(text: String) {
    use std::io::Write;
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let mut last = LAST.lock().unwrap();
    if *last == text { return; }
    let Some(path) = std::env::var_os("OOPSKEY_TRACE") else { return };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
    let (s, ms) = (now.as_secs() % 86400, now.subsec_millis());
    let line = format!("{:02}:{:02}:{:02}.{ms:03} {} {text}\\n", s / 3600, s / 60 % 60, s % 60, std::process::id());
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
    *last = text;
}

pub fn end_undo_step() {''')])
edit("watcher.rs", [
 ("        let Some(field) = self.reader.focused() else {\n            // Letters", '''        let read = self.reader.focused();
        let took = asked.elapsed().as_millis();
        if took > 300 { system::trace(format!("SLOW READ {took} ms")); }
        system::trace(match &read {
            Some(f) => format!("sees {:?} caret {:?} sel {} pressed {:?}", f.text, f.caret, f.has_selection, self.pressed),
            None => "sees no field".to_owned(),
        });
        let Some(field) = read else {
            // Letters'''),
 ("        if !field.correct(&correction, is_quiet) {\n            return false;\n        }\n", '''        let done = field.correct(&correction, is_quiet);
        system::trace(format!("at once {correction:?} -> {done}, looked {} ms ago", looked.elapsed().as_millis()));
        if !done {
            return false;
        }
'''),
 ("            self.returned = Some((correction, Instant::now()));\n        }\n        // A busy", '''            system::trace(format!("came back {correction:?}"));
            self.returned = Some((correction, Instant::now()));
        }
        // A busy'''),
 ("            if since.elapsed() > AWAY || is_pause() && field.deselect(correction, is_pause) {", '''            let (age, pause) = (since.elapsed(), is_pause());
            let done = age <= AWAY && pause && field.deselect(correction, is_pause);
            system::trace(format!("deselect pause {pause} modifier {} -> {done}", system::holds_modifier()));
            if age > AWAY || done {'''),
 ("        if !self.shows_all_that_was_typed(field, caret) || !field.is_for_prose() {", '''        let shows = self.shows_all_that_was_typed(field, caret);
        system::trace(format!("certain {shows} caret {caret} settled {:?} fresh {}", self.settled, self.fresh));
        if !shows || !field.is_for_prose() {'''),
 ("        let Some(correction) = self.auto.next(&mut self.checker, caret, rests) else {", '''        let asked = Instant::now();
        let next = self.auto.next(&mut self.checker, caret, rests);
        if next.is_some() || asked.elapsed().as_millis() > 100 {
            system::trace(format!("next rests {rests} took {} ms {next:?}", asked.elapsed().as_millis()));
        }
        let Some(correction) = next else {'''),
 ("        let Some((field, correction)) = self.catch_up(field, correction) else { return };", '''        let Some((field, correction)) = self.catch_up(field, correction) else {
            system::trace("did not catch up".to_owned());
            return;
        };'''),
 ("        if field.correct(&correction, is_quiet) {\n", '''        let done = field.correct(&correction, is_quiet);
        system::trace(format!("corrects {correction:?} -> {done}"));
        if done {
'''),
 ("            if made.is_in(&field.text) {\n", '''            system::trace(format!("expected {} after {} ms", made.is_in(&field.text), since.elapsed().as_millis()));
            if made.is_in(&field.text) {
'''),
])
edit("reader.rs", [("        let length = correction.wrong.chars().count() + correction.behind;\n        let kept = correction.kept();\n", '''        system::trace(format!("selected {selected:?} for {correction:?}"));
        let length = correction.wrong.chars().count() + correction.behind;
        let kept = correction.kept();
''')])
