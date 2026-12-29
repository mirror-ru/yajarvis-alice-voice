# Голос Станции (Rust) для YaJarvis

Плагин синтеза речи (TTS) через WebSocket API Яндекс Станции (`uniproxy`) для кастомных пайплайнов YaJarvis.

## Возможности

- Синтез речи голосами `shitova.us` (Алиса), `zahar` (Захар), `ermil` (Ермил), `jane` (Jane) и `oksana` (Оксана).
- Потоковая выдача PCM и обычный ответ с аудио в base64.
- Автоматическое деление длинного текста на части.
- Статический ARM64-бинарник для устройств YaJarvis на AArch64.
- Работа с `uniproxy` без отдельного API-ключа.

Плагин обращается к `wss://uniproxy.alice.yandex.net/uni.ws`. Для потокового TTS он также поднимает локальный HTTP-мост на `127.0.0.1`.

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

## Лицензия

Проект распространяется под лицензией GPL-3.

Copyright (c) 2026 [matveybardack]

Плагин является независимой разработкой сообщества и не является официальным продуктом Яндекса. Изменения внутреннего API могут повлиять на его работу.
