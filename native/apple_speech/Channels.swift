import AppKit
// Query only a registered service URL and known bundle IDs. Never open anything.
let args = Array(CommandLine.arguments.dropFirst())
guard args.count >= 2, let url = URL(string: args[1]), url.scheme == "https", url.host != nil else { exit(2) }
let ws = NSWorkspace.shared
let app = args.dropFirst(2).contains { ws.urlForApplication(withBundleIdentifier: $0) != nil }
let web = ws.urlForApplication(toOpen: url) != nil
let data = try JSONSerialization.data(withJSONObject: [args[0]: ["app": app, "browser": web]])
print(String(decoding: data, as: UTF8.self))
