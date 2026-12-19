import Foundation

/// Constants shared across Moltis DigitalOcean cloud deployments.
enum DigitalOceanConstants {
    static let apiBase = "https://api.digitalocean.com/v2"
    static let tokensURLString = "https://cloud.digitalocean.com/account/api/tokens"
    static let serverTag = "moltis-server"
    static let dropletImage = "ubuntu-24-04-x64"

    static var tokensURL: URL? {
        URL(string: tokensURLString)
    }
}

/// Assistant-tuned 1-tap presets for self-hosted Moltis droplets, complemented
/// by the full live DigitalOcean `/v2/sizes` catalog.
enum DropletPreset: String, CaseIterable, Identifiable, Codable, Sendable {
    case starter
    case standard
    case power
    case heavy

    var id: String { rawValue }

    var slug: String {
        switch self {
        case .starter: "s-1vcpu-2gb"
        case .standard: "s-2vcpu-4gb"
        case .power: "s-4vcpu-8gb"
        case .heavy: "s-8vcpu-16gb"
        }
    }

    var title: String {
        switch self {
        case .starter: "Starter"
        case .standard: "Standard"
        case .power: "Power"
        case .heavy: "Heavy"
        }
    }

    var subtitle: String {
        switch self {
        case .starter: "Chat, memory & scheduled routines"
        case .standard: "Recommended · Docker sandboxing & voice"
        case .power: "Headless browser & parallel tools"
        case .heavy: "Heavy builds & multi-agent workflows"
        }
    }

    var isRecommended: Bool { self == .standard }

    var vcpus: Int {
        switch self {
        case .starter: 1
        case .standard: 2
        case .power: 4
        case .heavy: 8
        }
    }

    var memoryGB: Int {
        switch self {
        case .starter: 2
        case .standard: 4
        case .power: 8
        case .heavy: 16
        }
    }

    var diskGB: Int {
        switch self {
        case .starter: 50
        case .standard: 80
        case .power: 160
        case .heavy: 320
        }
    }

    var estMonthlyUSD: Int {
        switch self {
        case .starter: 12
        case .standard: 24
        case .power: 48
        case .heavy: 96
        }
    }

    var summary: String {
        "\(vcpus) vCPU · \(memoryGB) GB · $\(estMonthlyUSD)/mo"
    }

    var fallbackSize: DropletSize {
        DropletSize(
            slug: slug,
            memoryMB: memoryGB * 1024,
            vcpus: vcpus,
            diskGB: diskGB,
            priceMonthly: Double(estMonthlyUSD),
            priceHourly: Double(estMonthlyUSD) / 672.0,
            regions: [],
            available: true,
            description: "Basic"
        )
    }
}

/// One DigitalOcean droplet SKU from `GET /v2/sizes`.
struct DropletSize: Codable, Equatable, Identifiable, Sendable {
    static let minMemoryMB = 2048

    let slug: String
    let memoryMB: Int
    let vcpus: Int
    let diskGB: Int
    let priceMonthly: Double
    let priceHourly: Double
    let regions: [String]
    let available: Bool
    let description: String

    var id: String { slug }
    var memoryGB: Int { (memoryMB + 512) / 1024 }

    enum CodingKeys: String, CodingKey {
        case slug, vcpus, regions, available, description
        case memoryMB = "memory"
        case diskGB = "disk"
        case priceMonthly = "price_monthly"
        case priceHourly = "price_hourly"
    }

    init(
        slug: String,
        memoryMB: Int,
        vcpus: Int,
        diskGB: Int,
        priceMonthly: Double,
        priceHourly: Double,
        regions: [String],
        available: Bool,
        description: String
    ) {
        self.slug = slug
        self.memoryMB = memoryMB
        self.vcpus = vcpus
        self.diskGB = diskGB
        self.priceMonthly = priceMonthly
        self.priceHourly = priceHourly
        self.regions = regions
        self.available = available
        self.description = description
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        slug = try container.decode(String.self, forKey: .slug)
        memoryMB = try container.decode(Int.self, forKey: .memoryMB)
        vcpus = try container.decode(Int.self, forKey: .vcpus)
        diskGB = try container.decode(Int.self, forKey: .diskGB)
        priceMonthly = try container.decode(Double.self, forKey: .priceMonthly)
        priceHourly = try container.decode(Double.self, forKey: .priceHourly)
        regions = try container.decodeIfPresent([String].self, forKey: .regions) ?? []
        available = try container.decodeIfPresent(Bool.self, forKey: .available) ?? true
        description = try container.decodeIfPresent(String.self, forKey: .description) ?? ""
    }

    func available(in region: String) -> Bool {
        available && (regions.isEmpty || regions.contains(region))
    }

    var tier: String {
        if slug.hasPrefix("c-") || slug.hasPrefix("c2-") { return "CPU-Optimized" }
        if slug.hasPrefix("g-") || slug.hasPrefix("gd-") { return "General Purpose" }
        if slug.hasPrefix("m-") || slug.hasPrefix("m3-") || slug.hasPrefix("m6-") {
            return "Memory-Optimized"
        }
        if slug.hasPrefix("so-") || slug.hasPrefix("so1_5-") { return "Storage-Optimized" }
        if slug.hasPrefix("gpu-") { return "GPU" }
        return "Basic"
    }

    /// The assistant preset matching this SKU, if any.
    var preset: DropletPreset? {
        DropletPreset.allCases.first { $0.slug == slug }
    }

    /// "2 vCPU · 4 GB · 80 GB NVMe".
    var specs: String {
        "\(vcpus) vCPU · \(memoryGB) GB · \(diskGB) GB NVMe"
    }

    /// "$24/mo" in USD as DigitalOcean bills.
    var monthlyPrice: String {
        let dollars = priceMonthly.formatted(
            .currency(code: "USD").precision(.fractionLength(0)).locale(Locale(identifier: "en_US"))
        )
        return "\(dollars)/mo"
    }

    /// "$0.036/hr" in USD.
    var hourlyPrice: String {
        let cents = priceHourly.formatted(
            .currency(code: "USD").precision(.fractionLength(3)).locale(Locale(identifier: "en_US"))
        )
        return "\(cents)/hr"
    }
}

/// Filters, searches, and resolves available sizes in a region.
enum DropletSizing {
    static func sizes(in region: String, from live: [DropletSize]) -> [DropletSize] {
        live.filter { $0.memoryMB >= DropletSize.minMemoryMB && $0.available(in: region) }
            .sorted { lhs, rhs in
                if lhs.vcpus != rhs.vcpus { return lhs.vcpus < rhs.vcpus }
                if lhs.memoryMB != rhs.memoryMB { return lhs.memoryMB < rhs.memoryMB }
                if lhs.priceMonthly != rhs.priceMonthly { return lhs.priceMonthly < rhs.priceMonthly }
                return lhs.slug < rhs.slug
            }
    }

    /// Matches a slug, preset title, tier, vCPU count, or GB amount.
    static func search(_ sizes: [DropletSize], query: String) -> [DropletSize] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !trimmed.isEmpty else { return sizes }
        return sizes.filter { size in
            size.slug.lowercased().contains(trimmed)
                || size.tier.lowercased().contains(trimmed)
                || (size.preset?.title.lowercased().contains(trimmed) ?? false)
                || "\(size.vcpus) vcpu".contains(trimmed)
                || "\(size.memoryGB) gb".contains(trimmed)
        }
    }

    static func resolve(desiredSlug: String, in region: String, from live: [DropletSize]) -> String? {
        if live.isEmpty { return desiredSlug }
        let available = sizes(in: region, from: live)
        guard !available.isEmpty else { return nil }
        if available.contains(where: { $0.slug == desiredSlug }) {
            return desiredSlug
        }
        let targetVCPUs: Int
        let targetMemoryMB: Int
        if let exact = live.first(where: { $0.slug == desiredSlug }) {
            targetVCPUs = exact.vcpus
            targetMemoryMB = exact.memoryMB
        } else if let preset = DropletPreset.allCases.first(where: { $0.slug == desiredSlug }) {
            targetVCPUs = preset.vcpus
            targetMemoryMB = preset.memoryGB * 1024
        } else {
            targetVCPUs = DropletPreset.standard.vcpus
            targetMemoryMB = DropletPreset.standard.memoryGB * 1024
        }
        return available.min { lhs, rhs in
            let scoreL = abs(lhs.vcpus - targetVCPUs) * 4 + abs(lhs.memoryMB - targetMemoryMB) / 1024
            let scoreR = abs(rhs.vcpus - targetVCPUs) * 4 + abs(rhs.memoryMB - targetMemoryMB) / 1024
            if scoreL != scoreR { return scoreL < scoreR }
            return lhs.priceMonthly < rhs.priceMonthly
        }?.slug
    }
}

/// One DigitalOcean datacenter region.
struct DigitalOceanRegion: Codable, Equatable, Identifiable, Sendable {
    let slug: String
    let name: String
    let available: Bool

    var id: String { slug }

    init(slug: String, name: String, available: Bool = true) {
        self.slug = slug
        self.name = name
        self.available = available
    }

    static let defaults: [DigitalOceanRegion] = [
        DigitalOceanRegion(slug: "nyc3", name: "New York 3"),
        DigitalOceanRegion(slug: "sfo3", name: "San Francisco 3"),
        DigitalOceanRegion(slug: "nyc1", name: "New York 1"),
        DigitalOceanRegion(slug: "atl1", name: "Atlanta 1"),
        DigitalOceanRegion(slug: "tor1", name: "Toronto 1"),
        DigitalOceanRegion(slug: "lon1", name: "London 1"),
        DigitalOceanRegion(slug: "ams3", name: "Amsterdam 3"),
        DigitalOceanRegion(slug: "fra1", name: "Frankfurt 1"),
        DigitalOceanRegion(slug: "sgp1", name: "Singapore 1"),
        DigitalOceanRegion(slug: "blr1", name: "Bangalore 1"),
        DigitalOceanRegion(slug: "syd1", name: "Sydney 1")
    ]
}

/// SSH key registered on the user's DigitalOcean account.
struct DigitalOceanSSHKey: Codable, Equatable, Identifiable, Sendable {
    let id: Int
    let name: String
    let fingerprint: String

    init(id: Int, name: String, fingerprint: String = "") {
        self.id = id
        self.name = name
        self.fingerprint = fingerprint
    }
}

/// Existing `moltis-server` droplet on the user's DigitalOcean account.
struct DropletSummary: Equatable, Identifiable, Sendable {
    let id: Int
    let name: String
    let status: String
    let region: String
    let sizeSlug: String
    let vcpus: Int
    let memoryMB: Int
    let ipv4: String?
    let createdAt: String

    var memoryGB: Int { (memoryMB + 512) / 1024 }

    var serverURL: String? {
        guard let ipv4 else { return nil }
        return "https://\(ipv4.replacingOccurrences(of: ".", with: "-")).sslip.io"
    }
}

/// Account resources fetched from DigitalOcean once signed in.
struct DigitalOceanCatalog: Equatable, Sendable {
    var sizes: [DropletSize] = []
    var regions: [DigitalOceanRegion] = DigitalOceanRegion.defaults
    var sshKeys: [DigitalOceanSSHKey] = []
    var droplets: [DropletSummary] = []
}
