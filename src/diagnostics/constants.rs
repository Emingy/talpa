pub(super) const CURL_FORMAT: &str =
    "TCP %{time_connect}s · TLS (Σ) %{time_appconnect}s · HTTP %{response_code} · Σ %{time_total}s";
pub(super) const READY: &str = "Подключено";
pub(super) const OFFLINE: &str = "Переподключение SSH";
pub(super) const DEGRADED: &str = "Сбой проверки";
pub(super) const NO_DOMAIN: &str = "Укажите домен для проверки DNS, маршрута и HTTPS";
pub(super) const RULE: &str = "Правило";
pub(super) const TOTAL: &str = "Итого";
pub(super) const ROUTE: &str = "Маршрут";
pub(super) const LOST: &str = "нет ответа от SSH-сервера";
