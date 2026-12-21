use std::time::Duration;
pub(super) const SAMPLE: Duration = Duration::from_secs(1);
pub(super) const PROBE: Duration = Duration::from_secs(15);
pub(super) const WAITING: &str = "Проверяем соединение…";
pub(super) const STOPPED: &str = "Остановлено";
pub(super) const PROCESSING: &str = "Состояние подключения меняется…";
pub(super) const FAILED: &str = "Ошибка подключения";
pub(super) const CHANGED: &str =
    "Настройки изменились в другом окне. Проверьте изменения и повторите сохранение.";
pub(super) const TIMEOUT: &str = "Диагностика не завершилась за 15 секунд";
