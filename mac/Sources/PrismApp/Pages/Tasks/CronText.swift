import Foundation

/// Says a cron line in words where the line is a common one.
enum CronText {
    private static let days = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"]

    static func describe(_ line: String) -> String {
        let parts = line.split(separator: " ").map(String.init)
        guard parts.count == 5 else { return line }
        let (minute, hour, day, month, weekday) = (parts[0], parts[1], parts[2], parts[3], parts[4])
        guard month == "*" else { return line }
        if hour == "*", day == "*", weekday == "*" {
            if minute == "*" { return "Every minute" }
            if minute.hasPrefix("*/"), let step = Int(minute.dropFirst(2)) { return "Every \(step) minutes" }
            if minute == "0" { return "Every hour" }
            return line
        }
        if hour.hasPrefix("*/"), minute == "0", day == "*", weekday == "*", let step = Int(hour.dropFirst(2)) { return "Every \(step) hours" }
        guard let h = Int(hour), let m = Int(minute), h < 24, m < 60 else { return line }
        let time = String(format: "%02d:%02d", h, m)
        if day == "*", weekday == "*" { return "Every day at \(time)" }
        if day == "*", weekday == "1-5" { return "Weekdays at \(time)" }
        if day == "*", let number = Int(weekday), (0...7).contains(number) { return "Every \(days[number % 7]) at \(time)" }
        if weekday == "*", let number = Int(day) { return "Day \(number) of every month at \(time)" }
        return line
    }
}
