import LocalStudioKit
import SwiftUI

struct EndpointSeed {
    var name = ""
    var baseUrl = ""
    var discovered: [ProviderModel]?
    var error: String?
}

struct EndpointSheetRequest: Identifiable {
    let id = UUID()
    let provider: ProviderStatus?
}

struct EndpointSheet: View {
    private struct Discovery {
        let base: String
        let models: [ProviderModel]
    }

    let pages: PagesStore
    let editing: ProviderStatus?
    @Environment(\.dismiss) private var dismiss
    @State private var name: String
    @State private var baseUrl: String
    @State private var api: ProviderApi
    @State private var key = ""
    @State private var clearKey = false
    @State private var preset = -1
    @State private var discovery: Discovery?
    @State private var selected: Set<String>
    @State private var testing = false
    @State private var saving = false
    @State private var error: String?

    private let presets = endpointPresets()

    init(pages: PagesStore, editing: ProviderStatus?, seed: EndpointSeed = EndpointSeed()) {
        self.pages = pages
        self.editing = editing
        _name = State(initialValue: editing?.name ?? seed.name)
        _baseUrl = State(initialValue: editing?.baseUrl ?? seed.baseUrl)
        _api = State(initialValue: editing?.api ?? ProviderApi.openAiCompatible)
        _discovery = State(initialValue: seed.discovered.map { Discovery(base: seed.baseUrl, models: $0) })
        _error = State(initialValue: seed.error)
        _selected = State(initialValue: Set((editing?.models ?? seed.discovered ?? []).map(\.id)))
    }

    var body: some View {
        VStack(spacing: 0) {
            Text(editing.map { "Edit \($0.name)" } ?? "Add Endpoint")
                .font(.headline)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 20)
                .padding(.top, 18)
            Form {
                Section {
                    if editing == nil {
                        Picker("Preset", selection: $preset) {
                            Text("Custom").tag(-1)
                            ForEach(presets.indices, id: \.self) { index in
                                Text(presets[index].name).tag(index)
                            }
                        }
                        .onChange(of: preset) { _, index in apply(preset: index) }
                    }
                    TextField("Name", text: $name, prompt: Text("My Endpoint"))
                    TextField("Base URL", text: $baseUrl, prompt: Text(verbatim: "https://api.example.com/v1"))
                        .onChange(of: baseUrl) { _, next in
                            if next != discovery?.base { invalidate() }
                        }
                    Picker("API", selection: $api) {
                        Text(ProviderApi.openAiCompatible.title).tag(ProviderApi.openAiCompatible)
                        Text(ProviderApi.openAiResponses.title).tag(ProviderApi.openAiResponses)
                        Text(ProviderApi.anthropic.title).tag(ProviderApi.anthropic)
                    }
                    .onChange(of: api) { invalidate() }
                    SecureField("API key", text: $key, prompt: Text(keyPrompt))
                        .disabled(clearKey)
                    if editing?.credential == .storedKey {
                        Toggle("Remove the saved key", isOn: $clearKey)
                    }
                } footer: {
                    Text("The key is saved in Eukhe's auth.json, readable only by you. Leave it empty for local servers that need none.")
                        .font(.callout)
                        .foregroundStyle(Theme.secondaryText)
                }
                Section {
                    HStack {
                        Button(testing ? "Testing…" : "Test Connection", action: test)
                            .disabled(testing || trimmedBase.isEmpty)
                        Spacer()
                        if let discovery {
                            Text("\(selected.count) of \(discovery.models.count) enabled")
                                .foregroundStyle(Theme.secondaryText)
                        }
                    }
                    if let error {
                        IconLabel(error, symbol: "exclamationmark.triangle.fill")
                            .foregroundStyle(Theme.danger)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if let models = discovery?.models {
                        ForEach(models, id: \.id) { model in
                            Toggle(isOn: binding(model.id)) {
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(model.name)
                                    if let detail = detail(model) {
                                        Text(detail)
                                            .font(.system(size: 11.5))
                                            .foregroundStyle(Theme.secondaryText)
                                    }
                                }
                            }
                            .toggleStyle(.checkbox)
                        }
                        HStack {
                            Button("Select All") { selected = Set(models.map(\.id)) }
                            Button("Select None") { selected = [] }
                        }
                    }
                } header: {
                    Text("Models")
                } footer: {
                    Text(modelsFooter)
                        .font(.callout)
                        .foregroundStyle(Theme.secondaryText)
                }
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .contentMargins(.top, 4, for: .scrollContent)
            Hairline()
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button(editing == nil ? "Add" : "Save", action: save)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!canSave)
            }
            .padding(16)
        }
        .frame(width: 500, height: 600)
        .background(Theme.canvas)
        .transaction { $0.disablesAnimations = true }
    }

    private var trimmedBase: String {
        baseUrl.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var trimmedName: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var trimmedKey: String {
        key.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var keyPrompt: String {
        if editing?.credential == .storedKey {
            return clearKey ? "The saved key will be removed" : "Saved · type to replace"
        }
        return "Optional"
    }

    private var modelsFooter: String {
        if discovery != nil {
            return "Only enabled models appear in the model picker."
        }
        if let editing {
            return "Test the connection to change which models are enabled; otherwise the current \(editing.modelsText) stay."
        }
        return "Test the connection to list the endpoint's models."
    }

    private var canSave: Bool {
        guard !saving, !trimmedName.isEmpty, !trimmedBase.isEmpty else { return false }
        if discovery != nil {
            return !selected.isEmpty
        }
        return editing != nil
    }

    private func detail(_ model: ProviderModel) -> String? {
        var parts: [String] = []
        if model.name != model.id { parts.append(model.id) }
        if model.contextWindow > 0 { parts.append("\(model.contextWindow / 1000)k context") }
        return parts.joined(separator: " · ").nonEmpty
    }

    private func binding(_ id: String) -> Binding<Bool> {
        Binding(
            get: { selected.contains(id) },
            set: { on in
                if on { selected.insert(id) } else { selected.remove(id) }
            }
        )
    }

    private func apply(preset index: Int) {
        guard presets.indices.contains(index) else { return }
        let preset = presets[index]
        name = preset.name
        baseUrl = preset.baseUrl
        api = preset.api
    }

    private func invalidate() {
        discovery = nil
        error = nil
    }

    private func test() {
        testing = true
        error = nil
        pages.discoverModels(baseUrl: trimmedBase, api: api, key: trimmedKey, provider: clearKey ? nil : editing?.id) { outcome in
            testing = false
            switch outcome {
            case .models(let base, let models):
                let existing = Set(editing?.models.map(\.id) ?? []).intersection(models.map(\.id))
                selected = existing.isEmpty ? Set(models.map(\.id)) : existing
                discovery = Discovery(base: base, models: models)
                baseUrl = base
                if trimmedName.isEmpty {
                    name = URL(string: base)?.host() ?? base
                }
            case .failed(let message):
                discovery = nil
                error = message
            }
        }
    }

    private func save() {
        let models = discovery.map { found in found.models.filter { selected.contains($0.id) } }
        let change: ProviderKey = clearKey ? .clear : trimmedKey.isEmpty ? .keep : .set(key: trimmedKey)
        let provider = CustomProvider(name: trimmedName, baseUrl: trimmedBase, api: api, key: change, models: models)
        saving = true
        error = nil
        let finished: (RequestOutcome) -> Void = { outcome in
            saving = false
            switch outcome {
            case .done: dismiss()
            case .failed(let message): error = message
            }
        }
        if let editing {
            pages.updateCustomProvider(editing.id, provider, finished: finished)
        } else {
            pages.addCustomProvider(provider, finished: finished)
        }
    }
}
