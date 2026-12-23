import CPantry
import UIKit

public enum Pantry {
    /// From the package's asset catalog.
    public static var jar: UIColor? { UIColor(named: "Jar", in: Bundle.module, compatibleWith: nil) }

    /// Read from the package's resource bundle.
    public static var shelf: String {
        guard let url = Bundle.module.url(forResource: "shelf", withExtension: "txt"),
            let text = try? String(contentsOf: url, encoding: .utf8)
        else { return "no shelf" }
        return "\(text.trimmingCharacters(in: .whitespacesAndNewlines)) x\(cpantry_count())"
    }
}
