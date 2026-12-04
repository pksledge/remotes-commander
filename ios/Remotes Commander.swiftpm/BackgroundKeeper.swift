import Foundation
import CoreLocation

/// The optional "keep connections open in the background" switch.
///
/// iOS suspends an app some seconds after it leaves the screen; an own
/// background task buys about half a minute, no more. Apps that receive
/// location updates are not suspended – a common way for SSH apps to keep
/// sessions alive, and what this class does while a session is open and the
/// person has switched it on. The position itself is neither read nor stored.
///
/// Apple's review guideline 2.5.4 allows background modes only for their
/// intended purpose, so this is fine for the private TestFlight group but would
/// need a visible location feature before a public App Store release.
@MainActor
final class BackgroundKeeper: NSObject, ObservableObject, CLLocationManagerDelegate {
    private let manager = CLLocationManager()
    private var wanted = false
    private var running = false
    @Published private(set) var authorization: CLAuthorizationStatus = .notDetermined

    /// Only a build that declares the background mode may ask for it (asking
    /// without it stops the app).
    static var possible: Bool {
        (Bundle.main.object(forInfoDictionaryKey: "UIBackgroundModes") as? [String])?.contains("location") == true
    }

    override init() {
        super.init()
        manager.delegate = self
        authorization = manager.authorizationStatus
    }

    var denied: Bool { authorization == .denied || authorization == .restricted }

    /// Asks for the permission (the system's own question, once).
    func request() {
        guard Self.possible, manager.authorizationStatus == .notDetermined else { return }
        manager.requestWhenInUseAuthorization()
    }

    /// `wanted`: the switch is on and at least one session is open. Updates have
    /// to start while the app is in front; they then carry on behind it.
    func update(wanted: Bool) {
        self.wanted = wanted
        apply()
    }

    private func apply() {
        guard Self.possible else { return }
        let allowed = manager.authorizationStatus == .authorizedWhenInUse || manager.authorizationStatus == .authorizedAlways
        if wanted && allowed {
            guard !running else { return }
            running = true
            // The coarsest there is: this is about staying awake, not about where.
            manager.desiredAccuracy = kCLLocationAccuracyThreeKilometers
            manager.pausesLocationUpdatesAutomatically = false
            manager.allowsBackgroundLocationUpdates = true
            manager.showsBackgroundLocationIndicator = true
            manager.startUpdatingLocation()
        } else if running {
            running = false
            manager.stopUpdatingLocation()
            manager.allowsBackgroundLocationUpdates = false
        }
    }

    nonisolated func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        let status = manager.authorizationStatus
        Task { @MainActor in
            self.authorization = status
            self.apply()
        }
    }

    nonisolated func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {}

    nonisolated func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {}
}
