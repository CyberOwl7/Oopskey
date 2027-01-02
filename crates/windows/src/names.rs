//! What people call a program.

/// Programs whose file is named otherwise than they are.
const KNOWN: [(&str, &str); 38] = [
    ("1password", "1Password"),
    ("acrobat", "Adobe Acrobat"),
    ("applicationframehost", "Windows app"),
    ("chrome", "Google Chrome"),
    ("cmd", "Command Prompt"),
    ("code", "Visual Studio Code"),
    ("conhost", "Console windows"),
    ("devenv", "Visual Studio"),
    ("excel", "Excel"),
    ("explorer", "File Explorer"),
    ("idea64", "IntelliJ IDEA"),
    ("keepass", "KeePass"),
    ("keepassxc", "KeePassXC"),
    ("libreoffice", "LibreOffice"),
    ("mintty", "Git Bash"),
    ("ms-teams", "Microsoft Teams"),
    ("msedge", "Microsoft Edge"),
    ("notepad++", "Notepad++"),
    ("olk", "Outlook"),
    ("onenote", "OneNote"),
    ("openconsole", "Console windows (new)"),
    ("outlook", "Outlook (classic)"),
    ("powerpnt", "PowerPoint"),
    ("powershell", "Windows PowerShell"),
    ("putty", "PuTTY"),
    ("pwsh", "PowerShell"),
    ("repodeck", "RepoDeck"),
    ("searchhost", "Windows Search"),
    ("soffice", "LibreOffice"),
    ("sublime_text", "Sublime Text"),
    ("systemsettings", "Windows Settings"),
    ("teams", "Microsoft Teams (classic)"),
    ("vlc", "VLC"),
    ("wezterm-gui", "WezTerm"),
    ("whatsapp", "WhatsApp"),
    ("windowsterminal", "Windows Terminal"),
    ("winword", "Word"),
    ("wordpad", "WordPad"),
];

/// The name of a program from that of its file, such as "Microsoft Edge" from "msedge.exe".
pub fn app(file: &str) -> String {
    let stem = file.len().saturating_sub(4);
    let name = match file.get(stem..) {
        Some(ending) if ending.eq_ignore_ascii_case(".exe") => &file[..stem],
        _ => file,
    };
    let known = KNOWN.iter().find(|(file, _)| file.eq_ignore_ascii_case(name));
    if let Some((_, name)) = known {
        return (*name).to_owned();
    }
    let mut letters = name.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::app;

    #[test]
    fn names_programs() {
        assert_eq!(app("msedge.exe"), "Microsoft Edge");
        assert_eq!(app("WindowsTerminal.EXE"), "Windows Terminal");
        assert_eq!(app("discord.exe"), "Discord");
        assert_eq!(app("übung"), "Übung");
        assert_eq!(app(""), "");
    }
}
