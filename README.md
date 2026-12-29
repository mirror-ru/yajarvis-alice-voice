# Модель Алиса для YaJarvis

Плагин синтеза речи (TTS) через WebSocket API Яндекс Станции (`uniproxy`) для кастомных пайплайнов YaJarvis.

## Возможности

- 13 голосов. Алиса (`shitova.us`), Алисс (`alyss`), Вальц (`valtz`), Джейн (`jane`), Ермил (`ermil`), Захар (`zahar`), Коля (`kolya`), Костя (`kostya`), Настя (`nastya`), Оксана (`oksana`), Оксана (мягкая) (`good_oksana`), Омаж (`omazh`), Саша (`sasha`).
- Потоковая выдача PCM и обычный ответ с аудио в base64.
- Автоматическое деление длинного текста на части.
- Статический ARM64-бинарник для устройств YaJarvis на AArch64.
- Работа с `uniproxy` без отдельного API-ключа.

Плагин обращается к `wss://uniproxy.alice.yandex.net/uni.ws`. Для потокового TTS он также поднимает локальный HTTP-мост на `127.0.0.1`.

Разрешение `events` позволяет заранее открыть соединение с UniProxy, пока ассистент готовит ответ, и закрыть его при завершении разговора. Плагин использует тип события, режим ассистента и ID профиля. Распознанный вопрос из события в UniProxy не передаётся. Вне разговора соединение хранится до 20 секунд, во время разговора предусмотрен таймаут на случай пропуска события.

Для озвучки отключите VPN именно для плагина «Модель Алиса». Ядро YaJarvis применяет выбранный маршрут и к локальному HTTP-потоку. Плагин проверяет маршрут перед синтезом и сообщает об ошибке, если выбран VPN.

## Установка

1. Соберите плагин для `aarch64-unknown-linux-musl` и упакуйте его в `jarvis-plugin-arm64.zip`.
2. В панели YaJarvis откройте **Настройки → Каталог → Плагины** и установите ZIP.
3. В настройках плагина выберите темп речи. Вариант «Из профиля ассистента» позволяет выбирать голос отдельно для каждого профиля. Если указать конкретный голос в настройках плагина, он будет звучать во всех профилях.
4. В профиле ассистента выберите «Модель Алиса» как провайдер синтеза речи.

## Тесты

Запускайте команды из корня проекта в PowerShell. Нужны Rust и Cargo через rustup, Git и инструменты сборки C++ для Windows с Windows SDK. При первом запуске Cargo скачает зависимости, включая SDK YaJarvis с GitHub.

```powershell
cargo test --locked
```

Тесты запускаются на компьютере. Для проверки синтеза используется локальный имитатор UniProxy, поэтому колонка и доступ к Яндексу не нужны. Чтобы проверить только обмен с процессом плагина, выполните `cargo test --locked --test rpc`.

## Сборка для Станции Мини 3

Установите Zig 0.17.1 и добавьте папку с `zig.exe` в PATH. Один раз подготовьте цель Linux ARM64 и инструмент кросс-компиляции.

```powershell
rustup target add aarch64-unknown-linux-musl
cargo install cargo-zigbuild --version 0.25.1 --locked
```

Соберите плагин и упакуйте два файла в корень ZIP.

```powershell
cargo zigbuild --locked --release --target aarch64-unknown-linux-musl
if ($LASTEXITCODE -ne 0) { throw 'Ошибка сборки' }
$binary = 'target\aarch64-unknown-linux-musl\release\alice-voice'
Compress-Archive -LiteralPath $binary, 'plugin.json' -DestinationPath 'jarvis-plugin-arm64.zip' -Force
```

Для установки используйте `jarvis-plugin-arm64.zip` из корня проекта. Когда зависимости уже в кэше, к командам `cargo test` и `cargo zigbuild` можно добавить `--offline`.

Если у вас подготовлена локальная папка `work` со скриптом и инструментами, запустите `& .\work\build-arm64.ps1 -Offline`. Скрипт проверит архитектуру и сохранит ZIP и SHA-256 в `..\outputs`. В свежем клоне используйте команды выше.

## Благодарности и первоисточники

- [station-voice-rs](https://github.com/matveybardack/station-voice-rs) — исходный Rust-проект.
- [yajarvis-station-voice (Go)](https://github.com/rsgrinko/yajarvis-station-voice) — исследование подхода.
- [Исследование API Станции (PR #139)](https://github.com/newfpv/YaJarvis/pull/139) — анализ протокола WebSocket `uniproxy` и форматов бинарных кадров.
- [YaJarvis](https://github.com/newfpv/YaJarvis) — проект и Plugin SDK.

