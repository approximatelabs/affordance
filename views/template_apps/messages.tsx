// Generic messages protocol for hosted chat APIs: turns and tools as JSON, no model tokens. A
// `chat` model binding (runtime::model::Chat) sends them to /chat/completions and writes the
// reply back as JSON (`syntax="chat"`, or `"chat:lumine"` when `syntax="lumine"` parses Lumine2
// actions out of the chat response's content). Records render from their fields, so drop `ids`.
export function MessagesApp({ children, system = "Use the available tools to interact with the app.", syntax = "chat" }) {
  const proto = syntax === "chat" ? "chat" : `chat:${syntax}`;
  return [messagesJson(templateInput(children, system)), <span label="protocol" syntax={proto} stop={[]} in_think={false}/>];
}
