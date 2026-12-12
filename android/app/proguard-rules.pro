# UniFFI: Kotlin-привязки вызывают JNA через рефлексию (Structure, Callback, Library) - не переименовывать и не вырезать
-keep class uniffi.** { *; }
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-dontwarn java.awt.**

# Termux terminal-view / terminal-emulator и наш RemoteSession в их пакете
-keep class com.termux.** { *; }
