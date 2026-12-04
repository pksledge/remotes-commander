# Fehlerbehebung: Installation auf iPhone und iPad

Stand: 11. November 2026

## Fehlerbild

Die App ließ sich aus Xcode nicht auf ein echtes iPhone oder iPad übertragen. Der Geräte-Build wurde vor der Installation durch Swift-Compilerfehler abgebrochen.

## Ursache

Das Projekt verwendet Swift 6 und die SSH-Bibliothek Citadel. Die Citadel-PTY-API besitzt noch keine vollständigen Swift-6-`Sendable`-Annotationen. Dadurch meldete der Compiler mögliche Data Races in `TerminalSession.swift` und verweigerte den Build.

## Korrektur

In `TerminalSession.swift` wurde Citadel im Kompatibilitätsmodus importiert:

```swift
@preconcurrency import Citadel
```

Die an `withPTY` übergebene Closure wurde außerdem ausdrücklich als `@Sendable` markiert:

```swift
try await client.withPTY(request) { @Sendable inbound, outbound in
    // Terminal-Ein- und Ausgabe
}
```

## Überprüfung

Der Geräte-Build wurde anschließend erfolgreich mit Xcode für `generic/platform=iOS` erstellt. Das App-Bundle ist für iPhone und iPad freigegeben, erfordert mindestens iOS 17 und wurde mit dem Apple-Development-Zertifikat signiert.

Die korrigierte App wurde erfolgreich auf folgenden Geräten installiert:

- iPhone 16 Pro Max (`iPhone16`)
- iPad Pro 13 Zoll (`iPad`)

Die App konnte anschließend auf dem iPad und auf dem entsperrten iPhone erfolgreich gestartet werden.

