//! What the plugin says, in the window's language: English, or Russian.

use crate::protocol::{Fault, Stop};
use crate::rclone::{Rclone, Said};

/// The language a call is answered in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Words {
    English,
    Russian,
}

/// What is wrong when it is wrong for every file, told by rclone's words:
/// its exit codes do not tell these apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trouble {
    NoSuchRemote,
    Locked,
    SignIn,
    Full,
    Silent,
    Old,
}

const TOLD_BY: [(Trouble, &[&str]); 6] = [
    (
        Trouble::NoSuchRemote,
        &["didn't find section in config file"],
    ),
    (
        Trouble::Locked,
        &[
            "unable to decrypt configuration",
            "config password",
            "configuration password",
        ],
    ),
    (
        Trouble::SignIn,
        &[
            "couldn't fetch token",
            "invalid_grant",
            "invalid_access_token",
            "expired_access_token",
            "token expired",
            "config reconnect",
            "empty token found",
            "401 unauthorized",
        ],
    ),
    (
        Trouble::Full,
        &[
            "storagequotaexceeded",
            "insufficient_space",
            "insufficient storage",
            "quotalimitreached",
            "over quota",
            "no space left",
            "not enough space",
        ],
    ),
    (
        Trouble::Silent,
        &[
            "no such host",
            "dial tcp",
            "i/o timeout",
            "connection refused",
            "network is unreachable",
            "tls handshake timeout",
        ],
    ),
    (Trouble::Old, &["unknown flag", "unknown command"]),
];

fn trouble_of(reason: &str) -> Option<Trouble> {
    let reason = reason.to_lowercase();
    TOLD_BY
        .iter()
        // A sign-in that got no answer is no sign-in withdrawn.
        .filter(|(trouble, _)| *trouble == Trouble::Silent)
        .chain(&TOLD_BY)
        .find(|(_, signs)| signs.iter().any(|sign| reason.contains(sign)))
        .map(|(trouble, _)| *trouble)
}

impl Words {
    /// The language kilna names, or English when it names none the plugin
    /// speaks.
    pub fn of(language: Option<&str>) -> Self {
        match language {
            Some(tag) if tag.starts_with("ru") => Self::Russian,
            _ => Self::English,
        }
    }

    pub fn not_installed(self, folder: &str) -> String {
        match (self, folder.is_empty()) {
            (Self::English, true) => "rclone was not found on this computer. Install it from rclone.org/downloads, or name its folder in the plugin's settings.".into(),
            (Self::English, false) => format!("There is no rclone in {folder}. Correct the folder in the plugin's settings, or clear it to have rclone looked for."),
            (Self::Russian, true) => "rclone на этом компьютере не найден. Установите его с rclone.org/downloads или укажите его папку в настройках плагина.".into(),
            (Self::Russian, false) => format!("В {folder} нет rclone. Поправьте папку в настройках плагина или очистите её, чтобы плагин искал сам."),
        }
    }

    /// No remote named: which there are to name.
    pub fn no_remote(self, known: &[String]) -> String {
        let named = known.join(", ");
        match (self, known.is_empty()) {
            (Self::English, true) => "rclone knows no storage yet. Run `rclone config` in a terminal to add one, then name it in the plugin's settings.".into(),
            (Self::English, false) => format!("Name one of rclone's remotes in the plugin's settings: {named}."),
            (Self::Russian, true) => "rclone пока не знает ни одного хранилища. Выполните в терминале `rclone config`, добавьте его и укажите имя в настройках плагина.".into(),
            (Self::Russian, false) => format!("Укажите в настройках плагина одно из хранилищ rclone: {named}."),
        }
    }

    /// A failure of `command`, said so that a person knows what to do.
    pub fn fault(self, command: &str, rclone: &Rclone, said: &Said) -> Fault {
        let name = rclone.remote.name();
        let Some(trouble) = trouble_of(&said.reason) else {
            let reason = if said.reason.is_empty() {
                format!("rclone: exit code {}", said.code)
            } else {
                said.reason.clone()
            };
            return self.failed(command, &reason).into();
        };
        let known = if trouble == Trouble::NoSuchRemote {
            rclone.remotes()
        } else {
            Vec::new()
        };
        Fault {
            said: self.trouble(trouble, name, &known, &said.reason),
            stop: Some(match trouble {
                Trouble::Full => Stop::Quota,
                Trouble::Silent => Stop::Unreachable,
                _ => Stop::SignedOut,
            }),
        }
    }

    fn trouble(self, trouble: Trouble, name: &str, known: &[String], reason: &str) -> String {
        match (self, trouble) {
            (Self::English, Trouble::NoSuchRemote) => {
                format!("rclone has no remote called {name}. {}", self.no_remote(known))
            }
            (Self::Russian, Trouble::NoSuchRemote) => {
                format!("У rclone нет хранилища {name}. {}", self.no_remote(known))
            }
            (Self::English, Trouble::Locked) => "rclone's configuration is under a password, and kilna cannot type it. Give it to rclone in the RCLONE_CONFIG_PASS or RCLONE_PASSWORD_COMMAND variable, and start kilna again.".into(),
            (Self::Russian, Trouble::Locked) => "Настройки rclone закрыты паролем, и ввести его kilna не может. Передайте пароль rclone через переменную RCLONE_CONFIG_PASS или RCLONE_PASSWORD_COMMAND и перезапустите kilna.".into(),
            (Self::English, Trouble::SignIn) => format!("{name} no longer takes rclone's sign-in. Run `rclone config reconnect {name}:` in a terminal."),
            (Self::Russian, Trouble::SignIn) => format!("{name} больше не принимает вход rclone. Выполните в терминале `rclone config reconnect {name}:`."),
            (Self::English, Trouble::Full) => format!("{name} has no space left for the file."),
            (Self::Russian, Trouble::Full) => format!("В {name} не осталось места для файла."),
            (Self::English, Trouble::Silent) => format!("{name} does not answer: {reason}"),
            (Self::Russian, Trouble::Silent) => format!("{name} не отвечает: {reason}"),
            (Self::English, Trouble::Old) => "This rclone is too old for the plugin. Update it to 1.66 or later.".into(),
            (Self::Russian, Trouble::Old) => "Этот rclone слишком стар для плагина. Обновите его до 1.66 или новее.".into(),
        }
    }

    pub fn failed(self, command: &str, reason: &str) -> String {
        let step = self.step(command);
        match self {
            Self::English => format!("Could not {step}: {reason}"),
            Self::Russian => format!("Не удалось {step}: {reason}"),
        }
    }

    pub fn cannot_move(self, name: &str) -> String {
        match self {
            Self::English => format!(
                "{name} cannot move a file without it coming down here first. Delete the copy there, and send the file again."
            ),
            Self::Russian => format!(
                "{name} не умеет переносить файл, не скачивая его сюда. Удалите там копию и отправьте файл заново."
            ),
        }
    }

    /// What a command does, for a failure of it.
    fn step(self, command: &str) -> &'static str {
        match (self, command) {
            (Self::English, "put") => "send the file",
            (Self::English, "get") => "bring the file back",
            (Self::English, "list") => "list the folder",
            (Self::English, "stat") => "find the file",
            (Self::English, "remove") => "delete the file",
            (Self::English, "move") => "move the file",
            (Self::English, "cancel") => "call the transfer off",
            (Self::English, _) => "tidy the folders",
            (Self::Russian, "put") => "отправить файл",
            (Self::Russian, "get") => "вернуть файл",
            (Self::Russian, "list") => "прочитать папку",
            (Self::Russian, "stat") => "найти файл",
            (Self::Russian, "remove") => "удалить файл",
            (Self::Russian, "move") => "перенести файл",
            (Self::Russian, "cancel") => "отменить передачу",
            (Self::Russian, _) => "убрать пустые папки",
        }
    }

    pub fn other_there(self, remote: &str) -> String {
        match self {
            Self::English => {
                format!("Something else is at {remote} already. It was left as it is.")
            }
            Self::Russian => {
                format!("По адресу {remote} уже лежит что-то другое. Оно не тронуто.")
            }
        }
    }

    pub fn gone(self, remote: &str) -> String {
        match self {
            Self::English => format!("There is no {remote} in the cloud."),
            Self::Russian => format!("В облаке нет {remote}."),
        }
    }

    pub fn arrived_other(self) -> &'static str {
        match self {
            Self::English => "it did not arrive at its size",
            Self::Russian => "он дошёл не того размера",
        }
    }

    pub fn unknown(self, command: &str) -> String {
        match self {
            Self::English => format!(
                "This storage plugin is asked put, get, list, stat, remove, cancel, move or prune, not {command}."
            ),
            Self::Russian => format!(
                "Этот плагин хранилища отвечает на put, get, list, stat, remove, cancel, move и prune, а не на {command}."
            ),
        }
    }

    pub fn bad_subject(self, field: &str) -> String {
        match self {
            Self::English => format!("kilna sent no {field} for the file."),
            Self::Russian => format!("kilna не передала {field} файла."),
        }
    }

    pub fn sending(self) -> &'static str {
        match self {
            Self::English => "Sending with rclone",
            Self::Russian => "Отправка через rclone",
        }
    }

    pub fn fetching(self) -> &'static str {
        match self {
            Self::English => "Bringing back with rclone",
            Self::Russian => "Возвращение через rclone",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_would_meet_every_file_is_told_from_what_meets_one() {
        for (reason, trouble) in [
            (
                "didn't find section in config file (\"gd\")",
                Some(Trouble::NoSuchRemote),
            ),
            (
                "couldn't fetch token: invalid_grant: maybe token expired? - try refreshing with \"rclone config reconnect gd:\"",
                Some(Trouble::SignIn),
            ),
            (
                "couldn't fetch token: Post \"https://example/token\": dial tcp: lookup example: no such host",
                Some(Trouble::Silent),
            ),
            (
                "googleapi: Error 403: The user's Drive storage quota has been exceeded., storageQuotaExceeded",
                Some(Trouble::Full),
            ),
            ("unknown flag: --partial-suffix", Some(Trouble::Old)),
            ("can't copy - source file is being updated", None),
            ("", None),
        ] {
            assert_eq!(trouble_of(reason), trouble, "{reason}");
        }
    }

    #[test]
    fn a_remote_left_empty_is_answered_with_the_ones_there_are() {
        assert_eq!(
            Words::English.no_remote(&["gdrive".into(), "nas".into()]),
            "Name one of rclone's remotes in the plugin's settings: gdrive, nas."
        );
        assert!(Words::Russian.no_remote(&[]).contains("rclone config"));
    }
}
