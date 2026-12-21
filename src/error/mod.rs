use std::fmt::{Display, Formatter};

#[derive(Debug)]
pub enum Error {
    Invalid(String),
    NewerSchema(u64),
    ConfigChanged,
    Conflict(String),
    Exhausted,
    Unavailable(String),
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NewerSchema(_) => "CFG_002",
            Self::ConfigChanged => "CFG_003",
            Self::Invalid(_) => "CFG_001",
            Self::Conflict(_) => "ROUTE_001",
            Self::Exhausted => "ROUTE_002",
            Self::Unavailable(_) => "NET_001",
        }
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let message = match self {
            Self::NewerSchema(version) => {
                format!("Версия настроек {version} требует более новой Talpa")
            }
            Self::ConfigChanged => {
                "Настройки изменились на диске. Перезагрузите конфигурацию".into()
            }
            Self::Invalid(field) => format!("Проверьте значение поля {field}"),
            Self::Conflict(route) => format!("Конфликт маршрутов: {route}"),
            Self::Exhausted => "В виртуальной подсети нет свободных адресов".into(),
            Self::Unavailable(name) => format!("Нет подключения: {name}"),
        };
        write!(f, "[{}] {message}", self.code())
    }
}
impl std::error::Error for Error {}
