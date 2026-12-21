<p align="center">
    <img alt="Logo" src="assets/logo.svg" width=150/>
</p>
<h1 align="center" style="border-bottom: none;">Talpa</h1>
<h6 align="center">System tray app — routes traffic for specific domains and IPs through an SSH SOCKS5 tunnel via a userspace TUN device.</h6>
<p align="center">
  <a href="LICENSE">
    <img alt="License" src="https://img.shields.io/npm/l/@emingy/core">
  </a>
</p>

---

## Why it needs root

Talpa operates at the network layer, which the OS guards behind elevated privileges. It requires root (Administrator on Windows) to:

- **Create the TUN device** — opening a virtual network interface (`utun` / `tun` / wintun) is a privileged operation.
- **Modify the routing table** — installing a Fake IP subnet and configured static routes so matched traffic flows through the TUN.
- **Reconfigure DNS** — installing per-domain split-DNS rules (macOS `/etc/resolver`, Linux `systemd-resolved`, Windows NRPT) and binding the local resolver on port `53` (a privileged port).

All of these are reversed on exit. Without elevation the tool cannot create the interface or change routing/DNS, so it must run as root (`sudo`) on macOS/Linux and elevated on Windows.

---

## Platform support

| Platform | Status |
|---|---|
| macOS | ✅ Supported — prebuilt `.app` / `.dmg` |
| Linux | ✅ Supported — prebuilt binary tarball |
| Windows | ✅ Supported — prebuilt binary zip |

Every OS-specific operation (routing, split-DNS, TUN setup) lives behind a platform layer (`src/platform/`) implemented per OS. Each release publishes artifacts for all three.

---

## Features

- Split DNS on macOS, Linux and Windows. Matched A queries receive a virtual IPv4 address. The TUN forwards TCP by domain through SSH SOCKS5. Static routes retain the original destination IP.
- A dedicated DNS tunnel and one initial traffic tunnel per distinct SSH target. Traffic tunnels scale independently up to `ssh.max_tunnels`. Existing connections finish before a tunnel is retired.
- DNS caching, request coalescing, refresh on hot cache hits and up to 30 seconds of stale answers on upstream I/O failures. Clearing the DNS cache preserves virtual addresses for the life of the process.
- Connection statistics, per-domain traffic, diagnostics, additional profiles and a built-in settings window in the tray.
- Automatic SSH restart with backoff and periodic network checks. The local process guard closes its SSH child if the parent exits.
- No UDP forwarding. Talpa attempts a local ICMP port-unreachable response to UDP/443 to encourage browser fallback to TCP.

---

## Build

```bash
cargo build --release
```

Binary: `target/release/talpa`

### macOS app bundle

```bash
# 1. Generate AppIcon.icns from assets/logo.svg (requires librsvg)
brew install librsvg
./scripts/make-icns.sh

# 2. Build the .app bundle
cargo install cargo-bundle
cargo bundle --release
```

App: `target/release/bundle/osx/Talpa.app`

Requirements: Rust stable. On Windows, place the x64 `wintun.dll` at `assets/wintun.dll` before building (see [assets/README.md](assets/README.md)) — it is embedded into the binary.

---

## Run

The tool creates a TUN device and changes routing/DNS, so it needs elevated privileges. An OpenSSH client and a key for `ssh.target` loaded in the SSH agent are required on all platforms.

```bash
# macOS / Linux
sudo ./target/release/talpa                  # uses the per-OS config path (or defaults)
sudo ./target/release/talpa /path/to/cfg.yml # explicit config path

# Windows (elevated PowerShell / cmd)
.\target\release\talpa.exe
```

Launching opens the tray menu with the proxy **stopped** — use **Start** to bring the pipeline up.

Per-OS runtime requirements:
- **Linux:** `systemd-resolved` (split-DNS), GTK3 + `libayatana-appindicator` (tray), `iproute2` (routing)
- **Windows:** PowerShell (routing + NRPT split-DNS); `wintun.dll` is embedded and extracted at startup
- **macOS:** no extra packages

---

## Configuration

Config is YAML. On first run, if the file is missing, a default template (the contents of [config.example.yml](config.example.yml)) is written to the standard per-OS location and loaded.

| Platform | Config path |
|---|---|
| macOS | `~/Library/Application Support/talpa/config.yml` |
| Linux | `~/.config/talpa/config.yml` |
| Windows | `%APPDATA%\talpa\config.yml` |

To use a custom path, pass it as the first argument: `sudo ./talpa /path/to/config.yml`

Open **Настройки** from the tray to edit the current configuration. Saving rewrites the YAML, including defaults, and removes comments. An active session restarts when applying the form. Keep a copy of hand-edited files. The tray Kill Switch toggle takes effect for new connections without restarting the SSH pool.

The first SSH target uses `socks.port` for traffic. Other listeners bind temporary IPv4 loopback ports. OpenSSH uses `StrictHostKeyChecking=accept-new` and rejects changed host keys. The SSH host must be reachable outside the configured routes. Stop an older Talpa instance before launching this build.

The default Fake IP network is `198.18.0.0/15`. Choose a separate IPv4 subnet if it overlaps your VPN or local networks. Virtual addresses remain assigned until the app exits. Restart clients that retain stale DNS entries across app restarts. AAAA, SVCB and HTTPS hints for proxied names are suppressed. Rules use the longest matching domain suffix, then exact names, one-level and recursive patterns in that order. Direct rules win exact ties. Static routes use the longest network prefix.

Example additional settings

```yaml
direct: ["public.example.org"]
profiles:
  - name: lab
    enabled: true
    target: user@lab-gateway
    domains: ["**.lab.example.org"]
    static_routes: ["172.22.*"]
```

**Fallback policy.** Direct fallback is off by default. When there is no healthy traffic tunnel, `direct_on_failure: true` or a match in `fallback_domains` permits a direct DNS lookup and a direct TCP connection for a proxied name. This may disclose the name to the configured direct resolver. `protected_domains` and `kill_switch: true` override that permission. Static IP routes have no direct fallback. The switch applies inside the running Talpa pipeline. It cannot enforce OS-wide filtering after a crash, on shutdown, or when applications bypass split DNS.

## Миграция настроек при обновлении

При первом запуске после обновления Talpa проверяет версию схемы `schema_version`. Для YAML без номера схемы Talpa сохраняет исходный файл рядом как `config.yml.v0.bak`, затем атомарно заменяет рабочий файл. Если копия уже есть, к имени добавляется номер. Комментарии и исходное форматирование сохраняются в резервной копии. Новые поля получают значения по умолчанию. При следующих запусках файл текущей версии остаётся без изменений.

В стандартном каталоге приоритет у `config.yml`. Если его нет, Talpa импортирует из старого `config.toml` домены, IPv4-маршруты, настройки SSH-туннеля и DNS. Исходный TOML остаётся на месте. Для SSH требуется ключ. Пароль, настройки системного прокси и порт старого локального прокси не переносятся. На Windows и Linux локальный DNS использует порт 53.

Неподдерживаемые параметры и более новая версия YAML останавливают миграцию до перезаписи файла. Для возврата к предыдущей версии закройте Talpa и восстановите исходный YAML из копии. Команда `diagnose` только читает настройки.

## Diagnostics

```bash
talpa diagnose
talpa diagnose api.example.org
talpa diagnose api.example.org /path/to/config.yml
cargo test --release --test transport -- --nocapture
```

The optional `probe_domain` must match a proxy rule. When set, the running app checks the remote DNS server and performs HTTPS HEAD requests through SOCKS about every 15 seconds. With a numeric SSH address, the same periodic check includes three ICMP echo requests. Leave it empty to avoid periodic requests to a site. HTTPS diagnostics require curl. For a numeric IPv4 SSH host, the report also samples three ICMP echo requests. Unanswered echo requests may reflect firewall policy. The standalone CLI can access the primary fixed SOCKS port. Use the tray for profiles using ephemeral ports.

The transport test compares ipstack and smoltcp over an in-memory link with one and four streams. It does not measure internet or SSH throughput.

---

## Domain patterns

| Pattern | Matches |
|---|---|
| `**.example.com` | `example.com`, `a.example.com`, `a.b.example.com` |
| `*.example.com` | `a.example.com` only (one level) |
| `example.com` | exact match only |

---

## Static routes

`tun.static_routes` are added once at startup and never expire (revalidated, but not TTL-managed):

| Pattern | Matches |
|---|---|
| `1.2.3.4` | exact address |
| `10.0.0.0/8` | entire subnet (CIDR) |
| `192.168.*` | equivalent to `192.168.0.0/16` |

---

## Releasing

```bash
./scripts/release.sh patch   # or minor / major / 1.2.3
git push && git push origin v<version>
```

The script bumps the version in `Cargo.toml`, commits, and creates a `v*` tag.
Pushing the tag triggers CI: builds the macOS `.app`/`.dmg`, the Linux tarball, and the Windows zip, then publishes a GitHub Release with auto-generated changelog.

---

## How it works

1. App starts with the proxy **stopped**
2. Click **Start**. Talpa opens the SSH listeners, verifies SOCKS5, creates the TUN interface, installs the virtual subnet and static routes, and configures split DNS.
3. For virtual addresses, Talpa opens SOCKS5 connections by domain. If that fails before data transfer, Talpa can retry through SSH using the configured remote DNS server. TLS validation stays with the client.
4. Open the traffic row for a snapshot of connections and byte counts. The displayed latency is the latest SOCKS connection time across active traffic tunnels.
5. Click **Stop** or **Quit** to remove Talpa routes, release DNS settings and stop its SSH processes.

## Обновление данных в трее и окнах

Во время подключения Talpa каждую секунду пересчитывает скорость и обновляет статистику в трее. Открытые окна показывают активные TCP-соединения, SSH-туннели и трафик. При запуске, остановке и ошибке подключения состояние передаётся сразу.

Окна диагностики используют общую проверку. Она запускается при открытии первого окна и затем каждые 15 секунд. После закрытия последнего окна дополнительные проверки прекращаются. Фоновая проверка состояния туннеля продолжает работать.

Изменения из трея и других окон попадают в открытые настройки. Если одно поле изменили одновременно, Talpa предлагает выбрать версию, сохраняя независимые правки. Списки доменов и маршрутов сравниваются целиком. Временно отключённые в трее домены отображаются отдельно. Если сохранить настройки не удалось, окно остаётся открытым с черновиком.
