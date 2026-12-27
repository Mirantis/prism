import PrismRuntime
import PrismUI
import SwiftUI

/// What an extension adds and what it may use, one line for each kind.
struct ExtensionFacts: View {
    private struct Fact: Identifiable { let title: String; let lines: [String]; var id: String { title } }

    private static let hooks = [
        "conversation-start": "Adds context when a conversation starts",
        "prompt-submit": "Sees every message before it is stored, and can refuse it",
        "before-tool": "Sees every tool call, and can refuse it",
        "after-tool": "Sees every tool result, and can change it",
        "turn-end": "Can ask the agent to go on when a turn ends",
    ]

    let item: Extension

    var body: some View {
        ForEach(facts) { fact in
            LabeledContent(fact.title) { Text(fact.lines.joined(separator: "\n")).multilineTextAlignment(.trailing).textSelection(.enabled) }
        }
    }

    private var facts: [Fact] {
        let does = [item.model ? "Uses the agent’s model" : nil, item.toolPolicy ? Self.hooks["before-tool"] : nil, item.resultFilter ? Self.hooks["after-tool"] : nil,
                    item.worker ? "Runs in the background while it is on" : nil].compactMap { $0 } + item.hooks.map { Self.hooks[$0] ?? $0 }
        return [
            Fact(title: "Commands", lines: item.commands.map { Self.named("/" + $0.name + ($0.argumentHint.map { " " + $0 } ?? ""), $0.description) }),
            Fact(title: "Tools", lines: item.tools.map { Self.named($0.name, $0.description) }),
            Fact(title: "Triggers", lines: item.triggers.map(Self.trigger)),
            Fact(title: "LLM providers", lines: item.llmProviders.map(Self.provider)),
            Fact(title: "Embedding providers", lines: item.embeddingProviders.map(Self.provider)),
            Fact(title: "Voice providers", lines: item.realtimeProviders.map(Self.provider)),
            Fact(title: "Also", lines: does),
            Fact(title: "Network access", lines: item.hosts),
            Fact(title: "Variables", lines: item.env.map { $0.name + ($0.set ? "" : " (not set)") }),
            Fact(title: "Adds to the prompt", lines: [item.prompt].compactMap { $0 }),
            Fact(title: "ID", lines: [item.id]),
        ].filter { !$0.lines.isEmpty }
    }

    private static func named(_ name: String, _ detail: String) -> String { detail.isEmpty ? name : "\(name) — \(detail)" }

    private static func trigger(_ trigger: Extension.Trigger) -> String {
        let source = trigger.webhookPath ?? trigger.intervalSeconds.map { "every " + Duration.seconds($0).formatted(.units(allowed: [.hours, .minutes, .seconds], width: .wide)) }
        return named([trigger.name, source].compactMap { $0 }.joined(separator: " · "), trigger.description)
    }

    private static func provider(_ provider: Extension.Provider) -> String {
        provider.name + (provider.models.isEmpty ? "" : " (\(provider.models.joined(separator: ", ")))") + (provider.selected ? ", in use" : "")
    }
}
