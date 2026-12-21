pub(super) const TITLE: &str = "Talpa · Настройки";
pub(super) const SAVE: &str = "Применить";
pub(super) const CANCEL: &str = "Отмена";
pub(super) const WARNING: &str = "При сохранении активное подключение будет перезапущено. Файл YAML будет записан заново без комментариев.";
pub(super) const ADD: &str = "+ Добавить";
pub(super) const CLOSE: &str = "Закрыть";
pub(super) const INVALID: &str = "Проверьте значение";
pub(super) const LABELS: &[(&str, &str)] = &[
    ("ssh", "SSH и масштабирование"),
    ("socks", "SOCKS5"),
    ("tun", "Интерфейс TUN"),
    ("dns", "DNS"),
    ("profiles", "Дополнительные профили"),
    ("domains", "Домены через прокси"),
    ("direct", "Прямые подключения"),
    ("target", "SSH · user@host"),
    ("port", "Порт"),
    ("name", "Название"),
    ("enabled", "Включён"),
    ("max_tunnels", "Максимум туннелей"),
    ("connections_per_tunnel", "Соединений на туннель"),
    ("cooldown_secs", "Пауза масштабирования, с"),
    ("idle_secs", "Простой, с"),
    ("address", "Адрес"),
    ("gateway", "Шлюз"),
    ("netmask", "Маска"),
    ("mtu", "MTU"),
    ("fake_ip_range", "Подсеть Fake IP"),
    ("buffer_size", "Буфер, байт"),
    ("nodelay", "TCP_NODELAY"),
    ("keepalive_secs", "TCP keepalive, с"),
    ("min_ttl_secs", "TTL Fake IP, с"),
    ("static_routes", "IP, CIDR или маска 192.168.*"),
    ("listen_addr", "Локальный DNS"),
    ("upstream_addr", "Прямой DNS"),
    ("upstream_socks_addr", "DNS через SSH"),
    ("kill_switch", "Kill Switch"),
    (
        "direct_on_failure",
        "Разрешить прямое подключение и DNS при сбое прокси",
    ),
    ("protected_domains", "Всегда блокировать при сбое"),
    (
        "fallback_domains",
        "Прямое подключение при сбое для доменов",
    ),
    ("probe_domain", "Проверочный домен HTTPS"),
];
pub(super) const CONFLICT: &str =
    "Одни и те же настройки изменены в двух окнах. Какие значения оставить для этих полей?";
pub(super) const MINE: &str = "Мои значения";
pub(super) const THEIRS: &str = "Из другого окна";
pub(super) const DISABLED: &str = "Временно отключены в трее";
pub(super) const SAVING: &str = "Сохранение…";
pub(super) const DISCONNECTED: &str = "Связь с Talpa прервана. Сохранение недоступно.";
