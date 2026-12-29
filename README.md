# Модель Алиса для YaJarvis

Плагин синтеза речи (TTS) через WebSocket API Яндекс Станции (`uniproxy`) для кастомных пайплайнов YaJarvis.

## Возможности

- 13 голосов. Алиса (`shitova.us`), Захар (`zahar`), Ермил (`ermil`), Джейн (`jane`), Оксана (`oksana`), Коля (`kolya`), Костя (`kostya`), Вальц (`valtz`), Омаж (`omazh`), Алисс (`alyss`), Настя (`nastya`), Саша (`sasha`) и мягкая Оксана (`good_oksana`).
- Потоковая выдача PCM и обычный ответ с аудио в base64.
- Автоматическое деление длинного текста на части.
- Статический ARM64-бинарник для устройств YaJarvis на AArch64.
- Работа с `uniproxy` без отдельного API-ключа.

Плагин обращается к `wss://uniproxy.alice.yandex.net/uni.ws`. Для потокового TTS он также поднимает локальный HTTP-мост на `127.0.0.1`.

Для озвучки отключите VPN именно для плагина «Модель Алиса». Ядро YaJarvis применяет выбранный маршрут и к локальному HTTP-потоку. Плагин проверяет маршрут перед синтезом и сообщает об ошибке, если выбран VPN.

## Установка

1. Соберите плагин для `aarch64-unknown-linux-musl` и упакуйте его в `jarvis-plugin-arm64.zip`.
2. В панели YaJarvis откройте **Настройки → Каталог → Плагины** и установите ZIP.
3. В настройках плагина выберите голос и темп речи.
4. В профиле ассистента выберите `station-voice-rs` как провайдер синтеза речи.

## Сборка

```sh
cargo build --release --target aarch64-unknown-linux-musl
```

## Благодарности и первоисточники

- [station-voice-rs](https://github.com/matveybardack/station-voice-rs) — исходный Rust-проект.
- [yajarvis-station-voice (Go)](https://github.com/rsgrinko/yajarvis-station-voice) — исследование подхода.
- [Исследование API Станции (PR #139)](https://github.com/newfpv/YaJarvis/pull/139) — анализ протокола WebSocket `uniproxy` и форматов бинарных кадров.
- [YaJarvis](https://github.com/newfpv/YaJarvis) — проект и Plugin SDK.

