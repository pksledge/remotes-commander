//  HausBausteine.swift – the look of the app ("Terminal Mint 2"): colours, cards, states, buttons.
//  The rules behind it: mint is the only accent, a state is always a SHAPE and a colour, what
//  needs a look comes first, shares are rings. Fonts are the dynamic text styles, so the text
//  size set on the device counts.

import SwiftUI

enum Haus {
    static let grund = Color(red: 0.024, green: 0.039, blue: 0.055)        // #060A0E
    static let karte = Color(red: 0.047, green: 0.067, blue: 0.090)        // #0C1117
    static let flaeche = Color(red: 0.075, green: 0.098, blue: 0.122)      // #13191F
    static let linie = Color(red: 0.129, green: 0.153, blue: 0.180)        // #21272E
    static let text = Color(red: 0.890, green: 0.914, blue: 0.929)         // #E3E9ED
    static let leise = Color(red: 0.663, green: 0.706, blue: 0.737)        // #A9B4BC
    static let sehrLeise = Color(red: 0.557, green: 0.604, blue: 0.639)    // #8E9AA3
    static let mint = Color(red: 0.310, green: 0.973, blue: 0.565)         // #4FF890
    static let aufMint = Color(red: 0.012, green: 0.059, blue: 0.020)      // #030F05
    static let mintFlaeche = Color(red: 0.059, green: 0.145, blue: 0.086)  // #0F2516
    static let mintLinie = Color(red: 0.141, green: 0.353, blue: 0.235)    // #245A3C
    static let gelb = Color(red: 0.914, green: 0.725, blue: 0.286)         // #E9B949
    static let gelbFlaeche = Color(red: 0.078, green: 0.071, blue: 0.043)  // #14120B
    static let gelbLinie = Color(red: 0.271, green: 0.224, blue: 0.078)    // #453914
    static let rot = Color(red: 0.973, green: 0.294, blue: 0.294)          // #F84B4B
    static let rotFlaeche = Color(red: 0.086, green: 0.051, blue: 0.063)   // #160D10
    static let rotLinie = Color(red: 0.290, green: 0.129, blue: 0.145)     // #4A2125
    static let grau = Color(red: 0.400, green: 0.447, blue: 0.482)         // #66727B
    /// Red as text: the full red is hard to read on the dark ground.
    static let rotText = Color(red: 1, green: 0.502, blue: 0.502)          // #FF8080
    static let radius: CGFloat = 14
}

enum HausZustand: Int, Comparable, Sendable {
    case grau, gruen, gelb, rot
    static func < (a: Self, b: Self) -> Bool { a.rawValue < b.rawValue }

    init(farbe: String) {
        switch farbe { case "gruen": self = .gruen; case "rot": self = .rot; case "grau": self = .grau; default: self = .gelb }
    }
    var symbol: String {
        switch self {
        case .gruen: "checkmark.circle.fill"
        case .gelb: "exclamationmark.triangle.fill"
        case .rot: "xmark.octagon.fill"
        case .grau: "minus.circle.fill"
        }
    }
    var farbe: Color { switch self { case .gruen: Haus.mint; case .gelb: Haus.gelb; case .rot: Haus.rot; case .grau: Haus.grau } }
    var wort: String {
        switch self {
        case .gruen: tr("in Ordnung", "OK")
        case .gelb: tr("Achtung", "Attention")
        case .rot: tr("Störung", "Fault")
        case .grau: tr("ohne Befund", "no result")
        }
    }
}

struct HausForm: View {
    let zustand: HausZustand
    init(_ zustand: HausZustand) { self.zustand = zustand }
    var body: some View { Image(systemName: zustand.symbol).foregroundStyle(zustand.farbe).accessibilityLabel(zustand.wort) }
}

private struct HausKarte: ViewModifier {
    var zustand: HausZustand?
    func body(content: Content) -> some View {
        let flaeche = zustand == .rot ? Haus.rotFlaeche : zustand == .gelb ? Haus.gelbFlaeche : Haus.karte
        let linie = zustand == .rot ? Haus.rotLinie : zustand == .gelb ? Haus.gelbLinie : Haus.linie
        content.padding(16).frame(maxWidth: .infinity, alignment: .leading)
            .background { RoundedRectangle(cornerRadius: Haus.radius).fill(flaeche).overlay(RoundedRectangle(cornerRadius: Haus.radius).strokeBorder(linie)) }
    }
}

extension View {
    /// `zustand` nur setzen, wenn die ganze Karte auffallen soll.
    func hausKarte(_ zustand: HausZustand? = nil) -> some View { modifier(HausKarte(zustand: zustand)) }
}

/// Lage: eine Form und EIN Satz in Klartext, darunter was auffaellt.
struct HausLage: View {
    let zustand: HausZustand
    let satz: String
    var zeile: String?
    var punkte: [String] = []
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 11) {
                HausForm(zustand).font(.title2)
                VStack(alignment: .leading, spacing: 3) {
                    Text(satz).font(.title2.weight(.semibold))
                    if let zeile { Text(zeile).font(.footnote).foregroundStyle(Haus.leise).monospacedDigit() }
                }
            }
            ForEach(punkte, id: \.self) { Text($0).fixedSize(horizontal: false, vertical: true) }
        }
        .hausKarte(zustand == .rot || zustand == .gelb ? zustand : nil)
        .accessibilityElement(children: .combine)
    }
}

/// Ein Anteil als Ring. Ab 85 % gelb, ab 95 % rot.
struct HausRing: View {
    let titel: String
    let prozent: Double
    var zusatz: String?
    @ScaledMetric(relativeTo: .title3) private var groesse: CGFloat = 84
    var body: some View {
        let farbe = prozent >= 95 ? Haus.rot : prozent >= 85 ? Haus.gelb : Haus.mint
        VStack(spacing: 7) {
            ZStack {
                Circle().stroke(Haus.linie, lineWidth: 8)
                Circle().trim(from: 0, to: min(max(prozent / 100, 0.004), 1))
                    .stroke(farbe, style: StrokeStyle(lineWidth: 8, lineCap: .round)).rotationEffect(.degrees(-90))
                Text("\(Int(prozent.rounded())) %").font(.headline).monospacedDigit().minimumScaleFactor(0.7).lineLimit(1).padding(10)
            }
            .frame(width: min(groesse, 116), height: min(groesse, 116))
            VStack(spacing: 1) {
                Text(titel).font(.subheadline.weight(.medium))
                if let zusatz { Text(zusatz).font(.footnote).foregroundStyle(Haus.leise) }
            }
            .multilineTextAlignment(.center)
        }
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(tr("\(titel) \(Int(prozent.rounded())) Prozent", "\(titel) \(Int(prozent.rounded())) percent") + (zusatz.map { ", \($0)" } ?? ""))
    }
}

/// Eine Zeile mit Zustand, Wort und Wert.
struct HausZeile: View {
    let titel: String
    let wert: String
    var zustand: HausZustand = .gruen
    var body: some View {
        HStack(spacing: 11) {
            HausForm(zustand).font(.footnote)
            Text(titel)
            Spacer(minLength: 8)
            Text(wert).foregroundStyle(Haus.leise).monospacedDigit().multilineTextAlignment(.trailing)
        }
        .font(.subheadline)
        .accessibilityElement(children: .combine)
    }
}

/// Zeile zum Aufklappen, ueber die ganze Breite antippbar.
struct HausAufklapper<Inhalt: View>: View {
    let titel: String
    @State private var offen: Bool
    @ViewBuilder let inhalt: Inhalt
    init(_ titel: String, offen: Bool = false, @ViewBuilder inhalt: () -> Inhalt) { self.titel = titel; _offen = State(initialValue: offen); self.inhalt = inhalt() }
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Button { withAnimation(.snappy) { offen.toggle() } } label: {
                HStack {
                    Text(titel).font(.subheadline.weight(.medium))
                    Spacer()
                    Image(systemName: "chevron.down").font(.footnote.weight(.semibold)).rotationEffect(.degrees(offen ? 180 : 0))
                }
                .foregroundStyle(Haus.leise).frame(minHeight: 44).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityHint(offen ? tr("Einklappen", "Collapse") : tr("Ausklappen", "Expand"))
            if offen { inhalt.transition(.opacity) }
        }
    }
}

/// Tasten: `.haupt` hoechstens einmal je Karte.
struct HausTaste: ButtonStyle {
    enum Art { case haupt, neben, gefahr }
    var art: Art = .neben
    var breit = false
    @Environment(\.isEnabled) private var frei
    func makeBody(configuration: Configuration) -> some View {
        let form = RoundedRectangle(cornerRadius: 12)
        configuration.label
            .font(.body.weight(art == .haupt ? .semibold : .medium))
            .foregroundStyle(art == .haupt ? Haus.aufMint : art == .gefahr ? Haus.rotText : Haus.text)
            .padding(.horizontal, 16).frame(maxWidth: breit ? .infinity : nil, minHeight: 48)
            .background { form.fill(art == .haupt ? Haus.mint : Haus.karte).overlay(form.strokeBorder(art == .haupt ? .clear : art == .gefahr ? Color(red: 0.416, green: 0.165, blue: 0.180) : Haus.linie)) }
            .contentShape(form)
            .opacity(frei ? 1 : 0.45)
            .scaleEffect(configuration.isPressed ? 0.97 : 1)
            .animation(.snappy(duration: 0.15), value: configuration.isPressed)
    }
}

extension ButtonStyle where Self == HausTaste {
    static var haupt: HausTaste { .init(art: .haupt) }
    static var hauptBreit: HausTaste { .init(art: .haupt, breit: true) }
    static var neben: HausTaste { .init(art: .neben) }
    static var nebenBreit: HausTaste { .init(art: .neben, breit: true) }
    static var gefahr: HausTaste { .init(art: .gefahr) }
}

// MARK: Lists and forms

/// A list on the dark ground with cards as rows. Swipe actions, search and all else stay the system's.
struct HausListe<Inhalt: View>: View {
    @ViewBuilder let inhalt: Inhalt
    var body: some View {
        List { HausZeilen { inhalt } }.hausSeite()
    }
}

/// The same for a form.
struct HausFormular<Inhalt: View>: View {
    @ViewBuilder let inhalt: Inhalt
    var body: some View {
        Form { HausZeilen { inhalt } }.hausSeite()
    }
}

private struct HausZeilen<Inhalt: View>: View {
    @ViewBuilder let inhalt: Inhalt
    var body: some View {
        Group { inhalt }
            .listRowBackground(Haus.karte)
            .listRowSeparatorTint(Haus.linie)
            .foregroundStyle(Haus.text, Haus.leise, Haus.sehrLeise)
    }
}

extension View {
    func hausSeite() -> some View {
        scrollContentBackground(.hidden).background(Haus.grund.ignoresSafeArea())
    }
}

/// What stands on the ground above the first card of a list: a card of its own, filters.
/// The heading of an empty section, because the list cuts its rows round at the corners.
struct HausKopf<Inhalt: View>: View {
    @ViewBuilder let inhalt: Inhalt
    var body: some View {
        Section {
        } header: {
            VStack(alignment: .leading, spacing: 12) { inhalt }
                .frame(maxWidth: .infinity, alignment: .leading)
                .font(.body)
                .foregroundStyle(Haus.text, Haus.leise, Haus.sehrLeise)
                .textCase(nil)
                .listRowInsets(EdgeInsets(top: 0, leading: 0, bottom: 4, trailing: 0))
        }
    }
}

/// A set of filters. iPhone: one row to swipe. iPad: it wraps, so that none is cut off in
/// the narrow column at the side.
struct HausAuswahl<Inhalt: View>: View {
    @ViewBuilder let inhalt: Inhalt
    var body: some View {
        if UIDevice.current.userInterfaceIdiom == .pad {
            Umbruch(abstand: 8) { inhalt }
        } else {
            ScrollView(.horizontal, showsIndicators: false) { HStack(spacing: 8) { inhalt } }
                .scrollClipDisabled()
        }
    }
}

/// Puts its parts next to each other and goes on in the next row when one is full.
private struct Umbruch: Layout {
    let abstand: CGFloat

    private func plaetze(_ breite: CGFloat, _ teile: Subviews) -> (CGSize, [CGRect]) {
        var x: CGFloat = 0, y: CGFloat = 0, hoehe: CGFloat = 0, weit: CGFloat = 0, felder: [CGRect] = []
        for t in teile {
            var g = t.sizeThatFits(.unspecified)
            // Longer than a whole row: it gets that row and shortens its text.
            if g.width > breite { g = t.sizeThatFits(ProposedViewSize(width: breite, height: nil)) }
            if x > 0, x + g.width > breite { x = 0; y += hoehe + abstand; hoehe = 0 }
            felder.append(CGRect(origin: CGPoint(x: x, y: y), size: g))
            weit = max(weit, x + g.width)
            x += g.width + abstand
            hoehe = max(hoehe, g.height)
        }
        return (CGSize(width: weit, height: y + hoehe), felder)
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        plaetze(proposal.width ?? .infinity, subviews).0
    }

    func placeSubviews(in b: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (t, f) in zip(subviews, plaetze(b.width, subviews).1) {
            t.place(at: CGPoint(x: b.minX + f.minX, y: b.minY + f.minY), proposal: ProposedViewSize(f.size))
        }
    }
}

/// The text below a section: quiet, and of a long one only the beginning until someone
/// wants the rest.
struct HausFuss: View {
    let text: String
    @State private var ganz = false
    init(_ text: String) { self.text = text }
    var body: some View {
        if text.count < 170 {
            Text(text).foregroundStyle(Haus.leise)
        } else {
            VStack(alignment: .leading, spacing: 0) {
                Text(text).foregroundStyle(Haus.leise).lineLimit(ganz ? nil : 2)
                Button(ganz ? tr("Weniger", "Less") : tr("Mehr dazu", "More about this")) { withAnimation(.snappy) { ganz.toggle() } }
                    .font(.footnote.weight(.semibold)).foregroundStyle(Haus.mint).buttonStyle(.borderless)
                    .frame(minHeight: 44).contentShape(Rectangle())
            }
        }
    }
}

/// A picture on a quiet tile. Grey unless `farbe` says something (a colour someone chose,
/// a kind of connection): then the tile is tinted with it.
struct HausBild: View {
    let symbol: String
    /// Without a colour of its own: grey on the plain surface.
    var farbe: Color?
    var getoent = true
    @ScaledMetric(relativeTo: .body) private var seite: CGFloat = 40
    var body: some View {
        Image(systemName: symbol)
            .font(.body.weight(.medium))
            .foregroundStyle(farbe ?? Haus.leise)
            .frame(width: min(seite, 60), height: min(seite, 60))
            .background {
                if let farbe, getoent {
                    RoundedRectangle(cornerRadius: 10).fill(farbe.opacity(0.16))
                } else {
                    RoundedRectangle(cornerRadius: 10).fill(Haus.flaeche).overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Haus.linie))
                }
            }
            .accessibilityHidden(true)
    }
}

/// A choice in a row of choices.
struct HausWahl: View {
    let titel: String
    var symbol: String?
    /// A colour of its own for the picture (the kinds of connection have one).
    var symbolFarbe: Color?
    var zahl: Int?
    let an: Bool
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                if let symbol { Image(systemName: symbol).font(.footnote).foregroundStyle(symbolFarbe ?? (an ? Haus.mint : Haus.text)) }
                Text(titel).font(.subheadline.weight(.medium))
                if let zahl { Text("\(zahl)").font(.footnote).monospacedDigit().foregroundStyle(an ? Haus.mint : Haus.sehrLeise) }
            }
            .foregroundStyle(an ? Haus.mint : Haus.text)
            .padding(.horizontal, 14)
            .frame(minHeight: 44)
            .background {
                RoundedRectangle(cornerRadius: 10).fill(an ? Haus.mintFlaeche : Haus.karte)
                    .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(an ? Haus.mintLinie : Haus.linie))
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(an ? .isSelected : [])
    }
}

/// How many of a number are in order: one segment each, the noticeable ones first.
struct HausSegmentRing: View {
    let zustaende: [HausZustand]
    let zahl: String
    let wort: String
    @ScaledMetric(relativeTo: .title3) private var groesse: CGFloat = 92
    var body: some View {
        let seite = min(groesse, 132)
        let teile = zustaende.sorted(by: >)
        ZStack {
            Canvas { bild, flaeche in
                let n = max(teile.count, 1)
                let luecke = n == 1 ? 0 : min(4.0, 120.0 / Double(n))
                let mitte = CGPoint(x: flaeche.width / 2, y: flaeche.height / 2)
                for i in 0..<n {
                    let von = -90 + 360 / Double(n) * Double(i) + luecke / 2
                    let bis = -90 + 360 / Double(n) * Double(i + 1) - luecke / 2
                    var bogen = Path()
                    bogen.addArc(center: mitte, radius: flaeche.width / 2 - 4, startAngle: .degrees(von), endAngle: .degrees(bis), clockwise: false)
                    let farbe = teile.indices.contains(i) && teile[i] != .grau ? teile[i].farbe : Haus.linie
                    bild.stroke(bogen, with: .color(farbe), lineWidth: 8)
                }
            }
            VStack(spacing: 0) {
                Text(zahl).font(.title2.weight(.semibold)).monospacedDigit()
                Text(wort).font(.footnote).foregroundStyle(Haus.leise)
            }
            .lineLimit(1).minimumScaleFactor(0.6).padding(14)
        }
        .frame(width: seite, height: seite)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(zahl) \(wort)")
    }
}

// MARK: Screens of a connection

/// The bar above a connection: its state as a shape, one line, and what can be done.
struct HausStatusleiste<Rechts: View>: View {
    let zustand: HausZustand
    var symbol: String?
    let text: String
    var technisch = false
    var laeuft = false
    @ViewBuilder let rechts: Rechts
    var body: some View {
        HStack(spacing: 9) {
            if laeuft {
                ProgressView().controlSize(.small)
            } else if let symbol {
                Image(systemName: symbol).font(.footnote).foregroundStyle(zustand == .gruen || zustand == .grau ? Haus.leise : zustand.farbe)
            } else {
                HausForm(zustand).font(.footnote)
            }
            Text(text)
                .font(technisch ? .footnote.monospaced() : .footnote)
                .foregroundStyle(Haus.leise)
                .lineLimit(technisch ? 1 : 3)
                .truncationMode(technisch ? .middle : .tail)
            Spacer(minLength: 0)
            rechts
        }
        .padding(.horizontal, 14)
        .frame(minHeight: 36)
        .padding(.vertical, 3)
        .background(Haus.karte)
        .overlay(alignment: .bottom) { Haus.linie.frame(height: 1) }
    }
}

extension HausStatusleiste where Rechts == EmptyView {
    init(zustand: HausZustand, symbol: String? = nil, text: String, technisch: Bool = false, laeuft: Bool = false) {
        self.init(zustand: zustand, symbol: symbol, text: text, technisch: technisch, laeuft: laeuft) { EmptyView() }
    }
}

/// In the middle of a screen that has nothing else to show: what is the matter, and the way on.
struct HausHinweis<Weiter: View>: View {
    var zustand: HausZustand?
    var symbol: String?
    var symbolFarbe: Color?
    let titel: String
    var text: String?
    @ViewBuilder let weiter: Weiter
    var body: some View {
        ScrollView {
            VStack(spacing: 14) {
                if let symbol {
                    Image(systemName: symbol).font(.largeTitle).foregroundStyle(zustand?.farbe ?? symbolFarbe ?? Haus.leise)
                } else if let zustand {
                    HausForm(zustand).font(.largeTitle)
                }
                Text(titel).font(.title3.weight(.semibold))
                if let text, !text.isEmpty { Text(text).foregroundStyle(Haus.leise).textSelection(.enabled) }
                weiter
            }
            .multilineTextAlignment(.center)
            .foregroundStyle(Haus.text)
            .frame(maxWidth: 460)
            .padding(24)
            .frame(maxWidth: .infinity)
        }
        .scrollBounceBehavior(.basedOnSize)
        .defaultScrollAnchor(.center, for: .alignment)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Haus.grund)
    }
}

extension HausHinweis where Weiter == EmptyView {
    init(zustand: HausZustand? = nil, symbol: String? = nil, titel: String, text: String? = nil) {
        self.init(zustand: zustand, symbol: symbol, titel: titel, text: text) { EmptyView() }
    }
}

/// While something is being connected.
struct HausWarten: View {
    let text: String
    var body: some View {
        VStack(spacing: 14) {
            ProgressView().controlSize(.large)
            Text(text).multilineTextAlignment(.center).foregroundStyle(Haus.leise)
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Haus.grund)
    }
}

/// The two fingerprints of a certificate that changed.
struct HausAbdruecke: View {
    let gemerkt: String
    let gezeigt: String
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(tr("Gemerkt", "Remembered")).font(.footnote).foregroundStyle(Haus.leise)
            Text(gemerkt).font(.footnote.monospaced())
            Text(tr("Jetzt gezeigt", "Shown now")).font(.footnote).foregroundStyle(Haus.leise).padding(.top, 6)
            Text(gezeigt).font(.footnote.monospaced())
        }
        .multilineTextAlignment(.leading)
        .textSelection(.enabled)
        .hausKarte()
    }
}

/// A field with its name above it. A placeholder alone is gone as soon as the field is
/// filled, and then nobody can tell the second address from a tag.
struct HausBeschriftung: ViewModifier {
    let name: String
    func body(content: Content) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(name).font(.footnote).foregroundStyle(Haus.leise)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityHidden(true)
            content.accessibilityLabel(name)
        }
        .padding(.vertical, 2)
    }
}

/// A field on its own (outside a form).
struct HausFeld: ViewModifier {
    func body(content: Content) -> some View {
        content
            .textFieldStyle(.plain)
            .multilineTextAlignment(.leading)
            .padding(.horizontal, 14)
            .frame(minHeight: 48)
            .background { RoundedRectangle(cornerRadius: 12).fill(Haus.flaeche).overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Haus.linie)) }
    }
}

extension View {
    func hausFeld() -> some View { modifier(HausFeld()) }
    func beschriftet(_ name: String) -> some View { modifier(HausBeschriftung(name: name)) }
}
