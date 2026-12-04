import SwiftUI
import WebKit

// A host's web page (Proxmox, a backup server, a router) inside the app, with the
// stored sign-in filled into the page's form. Same rules as on the PC: the sign-in
// only ever goes to the page it was stored for (same scheme, host and port), and
// the sign-in button is pressed at most once per page view.

/// What a web screen shows: the page and which host it belongs to.
struct WebTarget: Identifiable, Hashable {
    let id = UUID()
    let title: String
    let login: WebLogin
}

enum WebSignIn {
    /// The script that fills the form; empty when nothing is to be filled.
    static func script(_ w: WebLogin, submit: Bool? = nil) -> String {
        guard w.fill, !(w.username.isEmpty && w.password.isEmpty) else { return "" }
        func js(_ s: String) -> String {
            guard let d = try? JSONEncoder().encode(s), let t = String(data: d, encoding: .utf8) else { return "\"\"" }
            return t
        }
        let doSubmit = submit ?? w.submit
        return """
        (function() {
          var ORIGIN = \(js(w.origin)), USER = \(js(w.username.trimmingCharacters(in: .whitespaces))), PASS = \(js(w.password)), SUBMIT = \(doSubmit ? "true" : "false");
          if (location.origin.toLowerCase() !== ORIGIN) return;
          if (window.top !== window) return;
          function visible(e) {
            if (!e || e.disabled || e.readOnly) return false;
            var r = e.getBoundingClientRect();
            return r.width > 0 && r.height > 0 && getComputedStyle(e).visibility !== 'hidden';
          }
          function put(e, v) {
            var d = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value');
            e.focus();
            d.set.call(e, v);
            ['input', 'change', 'keyup'].forEach(function(n) { e.dispatchEvent(new Event(n, { bubbles: true })); });
          }
          function userField(pw) {
            var all = Array.prototype.slice.call(document.querySelectorAll('input'));
            var cand = all.filter(function(e) {
              var t = (e.type || 'text').toLowerCase();
              return visible(e) && (t === 'text' || t === 'email' || t === 'tel' || t === '');
            });
            var named = cand.filter(function(e) {
              return /user|login|name|mail|account|benutzer|konto/i.test((e.name || '') + ' ' + (e.id || '') + ' ' + (e.autocomplete || ''));
            });
            if (named.length) return named[0];
            var before = cand.filter(function(e) { return e.compareDocumentPosition(pw) & Node.DOCUMENT_POSITION_FOLLOWING; });
            return before.length ? before[before.length - 1] : null;
          }
          function button(pw) {
            var form = pw.form || pw.closest('form') || document;
            var b = form.querySelector('button[type=submit], input[type=submit]');
            if (b && visible(b)) return b;
            var all = Array.prototype.slice.call(document.querySelectorAll('button, a.x-btn, [role=button], input[type=button]'));
            var hit = all.filter(function(e) {
              return visible(e) && /^(anmelden|login|log in|sign in|einloggen|weiter)$/i.test((e.innerText || e.value || '').trim());
            });
            return hit.length ? hit[0] : null;
          }
          var tries = 0, done = false;
          function attempt() {
            if (done || tries++ > 60) return;
            var pws = Array.prototype.slice.call(document.querySelectorAll('input[type=password]')).filter(visible);
            if (!pws.length) { setTimeout(attempt, 500); return; }
            var pw = pws[0];
            var u = userField(pw);
            if (u && USER && !u.value) put(u, USER);
            if (PASS && !pw.value) put(pw, PASS);
            done = true;
            if (!SUBMIT || !PASS) return;
            var key = 'rc-signin-' + ORIGIN;
            try {
              if (sessionStorage.getItem(key)) return;
              sessionStorage.setItem(key, '1');
            } catch (e) { return; }
            setTimeout(function() {
              var b = button(pw);
              if (b) { b.click(); return; }
              pw.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true }));
              if (pw.form && pw.form.requestSubmit) pw.form.requestSubmit();
            }, 350);
          }
          if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', attempt); else attempt();
        })();
        """
    }
}

/// Holds the web view so the bar above it can go back, reload and fill in again.
@MainActor
final class WebModel: NSObject, ObservableObject, WKNavigationDelegate {
    let login: WebLogin
    let view: WKWebView
    @Published var loading = false
    @Published var address = ""
    @Published var error: String?
    @Published var canGoBack = false
    @Published var canGoForward = false
    /// The page showed another certificate than the one this device remembers for it.
    /// Nothing was loaded; the screen asks what to do.
    @Published var certChanged: CertChange?

    struct CertChange: Equatable {
        let host: String
        let port: Int
        let known: String
        let shown: String
    }

    init(login: WebLogin) {
        self.login = login
        let config = WKWebViewConfiguration()
        // Each page keeps its own sign-in cookies for the time the app runs.
        config.websiteDataStore = .default()
        let script = WebSignIn.script(login)
        if !script.isEmpty {
            config.userContentController.addUserScript(WKUserScript(source: script, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        }
        view = WKWebView(frame: .zero, configuration: config)
        view.allowsBackForwardNavigationGestures = true
        super.init()
        view.navigationDelegate = self
        address = login.fullURL
        home()
    }

    func home() {
        guard let url = URL(string: login.fullURL) else {
            error = "Die Adresse ist nicht lesbar: \(login.fullURL)"
            return
        }
        error = nil
        view.load(URLRequest(url: url))
    }

    /// The person looked at the changed certificate and takes it: remembered, loaded again.
    func acceptChangedCertificate() {
        guard let c = certChanged else { return }
        WebCerts.remember(c.shown, host: c.host, port: c.port)
        certChanged = nil
        home()
    }

    func fillAgain() {
        var l = login
        l.fill = true
        let script = WebSignIn.script(l, submit: false)
        if !script.isEmpty { view.evaluateJavaScript(script, completionHandler: nil) }
    }

    private func refresh() {
        address = view.url?.absoluteString ?? login.fullURL
        canGoBack = view.canGoBack
        canGoForward = view.canGoForward
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        loading = true
        error = nil
        refresh()
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        loading = false
        refresh()
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        loading = false
        refresh()
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        loading = false
        self.error = error.localizedDescription
        refresh()
    }

    /// A page with its own certificate is accepted only when the host says so, only for
    /// the very page that was stored (machine and port), and only with the certificate
    /// this device has seen for it before. The first one seen is remembered; another one
    /// is not accepted – the page isn't loaded, nothing is filled in, and the screen asks.
    func webView(_ webView: WKWebView, respondTo challenge: URLAuthenticationChallenge) async -> (URLSession.AuthChallengeDisposition, URLCredential?) {
        let space = challenge.protectionSpace
        guard space.authenticationMethod == NSURLAuthenticationMethodServerTrust, let trust = space.serverTrust else {
            return (.performDefaultHandling, nil)
        }
        let fingerprint = WebCerts.fingerprint(of: trust) ?? ""
        let known = WebCerts.known(host: space.host, port: space.port)
        switch WebCerts.verdict(stored: WebCerts.place(of: login.fullURL), ownCertificate: login.selfSigned, host: space.host, port: space.port, fingerprint: fingerprint, known: known) {
        case .notOurs:
            return (.performDefaultHandling, nil)
        case .known:
            return (.useCredential, URLCredential(trust: trust))
        case .remember:
            // A certificate the system accepts by itself needs no exception and is not
            // pinned: it is renewed every few weeks, and each renewal would ask.
            if SecTrustEvaluateWithError(trust, nil) { return (.performDefaultHandling, nil) }
            WebCerts.remember(fingerprint, host: space.host, port: space.port)
            return (.useCredential, URLCredential(trust: trust))
        case .changed:
            certChanged = CertChange(host: space.host.lowercased(), port: space.port, known: known ?? "", shown: fingerprint)
            return (.cancelAuthenticationChallenge, nil)
        }
    }
}

struct WebViewBox: UIViewRepresentable {
    let model: WebModel

    func makeUIView(context: Context) -> WKWebView { model.view }

    func updateUIView(_ view: WKWebView, context: Context) {}
}

struct WebScreen: View {
    let target: WebTarget
    /// One side of a workspace: that screen has the button to close, this one doesn't.
    let embedded: Bool
    @StateObject private var model: WebModel
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL

    init(target: WebTarget, embedded: Bool = false) {
        self.target = target
        self.embedded = embedded
        _model = StateObject(wrappedValue: WebModel(login: target.login))
    }

    private var secure: Bool { model.address.hasPrefix("https://") }

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                HStack(spacing: 8) {
                    Circle()
                        .fill(model.error != nil ? Theme.danger : (model.loading ? Theme.warn : (secure && !target.login.selfSigned ? Theme.accent : (secure ? Theme.warn : Theme.dim))))
                        .frame(width: 8, height: 8)
                    Text(model.address)
                        .font(.system(.caption, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer(minLength: 0)
                    if model.loading { ProgressView().controlSize(.small) }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 7)
                .background(Theme.surface)
                if let c = model.certChanged {
                    VStack(spacing: 12) {
                        Image(systemName: "exclamationmark.shield").font(.system(size: 40)).foregroundStyle(Theme.danger)
                        Text("Das Zertifikat dieser Seite hat sich geändert").font(.headline).multilineTextAlignment(.center)
                        Text("\(c.host):\(String(c.port)) zeigt ein anderes Zertifikat als das, das dieses Gerät sich gemerkt hat. Das kommt nach einer Neuinstallation oder Erneuerung des Zertifikats vor – oder wenn sich etwas zwischen dieses Gerät und die Seite geschoben hat. Die Seite wurde nicht geladen, die Anmeldung nicht ausgefüllt.")
                            .font(.subheadline).foregroundStyle(.secondary).multilineTextAlignment(.center)
                        VStack(alignment: .leading, spacing: 6) {
                            Text("Gemerkt").font(.caption).foregroundStyle(.secondary)
                            Text(WebCerts.groups(c.known)).font(.system(.caption, design: .monospaced))
                            Text("Jetzt gezeigt").font(.caption).foregroundStyle(.secondary)
                            Text(WebCerts.groups(c.shown)).font(.system(.caption, design: .monospaced))
                        }
                        .padding(12)
                        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 10))
                        Button("Neues Zertifikat annehmen und laden") { model.acceptChangedCertificate() }
                            .buttonStyle(.bordered)
                    }
                    .padding(24)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Theme.background)
                } else if let e = model.error {
                    VStack(spacing: 10) {
                        Text("Die Seite konnte nicht geöffnet werden").font(.headline)
                        Text(e).font(.subheadline).foregroundStyle(.secondary).multilineTextAlignment(.center)
                        if secure && !target.login.selfSigned {
                            Text("Verwendet die Seite ein eigenes Zertifikat (Proxmox, PBS, viele Geräte im Heimnetz)? Dann im Host unter Web „Eigenes Zertifikat annehmen“ einschalten.")
                                .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
                        }
                        Button("Noch einmal versuchen") { model.home() }.buttonStyle(.borderedProminent)
                    }
                    .padding(24)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Theme.background)
                } else {
                    WebViewBox(model: model)
                }
            }
            .navigationTitle(target.title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if !embedded {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Schließen") { dismiss() }
                    }
                }
                ToolbarItemGroup(placement: .bottomBar) {
                    Button { model.view.goBack() } label: { Image(systemName: "chevron.left") }
                        .disabled(!model.canGoBack)
                    Button { model.view.goForward() } label: { Image(systemName: "chevron.right") }
                        .disabled(!model.canGoForward)
                    Button { model.view.reload() } label: { Image(systemName: "arrow.clockwise") }
                    Button { model.home() } label: { Image(systemName: "house") }
                    Spacer()
                    if !(target.login.username.isEmpty && target.login.password.isEmpty) {
                        Button { model.fillAgain() } label: { Label("Anmeldung", systemImage: "key.fill") }
                    }
                    Button {
                        if let u = URL(string: model.address) { openURL(u) }
                    } label: { Image(systemName: "safari") }
                }
            }
        }
    }
}
