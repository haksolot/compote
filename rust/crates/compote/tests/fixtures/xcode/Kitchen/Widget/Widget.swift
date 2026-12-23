import Pantry
import SwiftUI
import WidgetKit

struct Entry: TimelineEntry {
    let date: Date
}

struct Provider: TimelineProvider {
    func placeholder(in context: Context) -> Entry { Entry(date: .now) }
    func getSnapshot(in context: Context, completion: @escaping (Entry) -> Void) {
        completion(Entry(date: .now))
    }
    func getTimeline(in context: Context, completion: @escaping (Timeline<Entry>) -> Void) {
        completion(Timeline(entries: [Entry(date: .now)], policy: .never))
    }
}

@main
struct KitchenWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "KitchenWidget", provider: Provider()) { _ in
            Text(Pantry.shelf).containerBackground(.background, for: .widget)
        }
    }
}
