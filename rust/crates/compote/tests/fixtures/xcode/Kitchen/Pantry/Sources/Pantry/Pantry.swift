import CPantry
import Foundation

public enum Pantry {
    /// Read from the package's resource bundle.
    public static var shelf: String {
        guard let url = Bundle.module.url(forResource: "shelf", withExtension: "txt"),
            let text = try? String(contentsOf: url, encoding: .utf8)
        else { return "no shelf" }
        return "\(text.trimmingCharacters(in: .whitespacesAndNewlines)) x\(cpantry_count())"
    }
}
