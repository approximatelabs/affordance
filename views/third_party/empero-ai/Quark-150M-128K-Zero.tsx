// Converted from the chat template of empero-ai/Quark-150M-128K-Zero by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let esc_0 = ctx["esc"];
  let tool_json_0 = ctx["tool_json"];
  let tools_section_0 = ctx["tools_section"];
  let turn_0 = ctx["turn"];
  let has_tools_0 = ctx["has_tools"];
  let z_0 = ctx["z"];
  let t_0 = ctx["t"];
  let params_0 = ctx["params"];
  let props_0 = ctx["props"];
  let p_0 = ctx["p"];
  let t0_0 = ctx["t0"];
  let p0_0 = ctx["p0"];
  let a0_0 = ctx["a0"];
  let bos_token_0 = ctx["bos_token"];
  let tools_0 = ctx["tools"] ?? null;
  let messages_0 = ctx["messages"];
  let role_0 = ctx["role"];
  let content_0 = ctx["content"];
  let thought_0 = ctx["thought"];
  let f_0 = ctx["f"];
  let args_0 = ctx["args"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  let enable_thinking_0 = ctx["enable_thinking"];
  esc_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_2 = k.caller;
    let text_1 = p.length > 0 ? p[0] : "text" in k ? k["text"] : undefined;
    let z_3 = z_0;
    z_3 = "\u200b";
    out.push(J.str(J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", text_1, "<|endoftext|>", J.concat("<", z_3, "|endoftext|>")), "<|pad|>", J.concat("<", z_3, "|pad|>")), "[SYSTEM]", J.concat("[", z_3, "SYSTEM]")), "[/SYSTEM]", J.concat("[", z_3, "/SYSTEM]")), "[USER]", J.concat("[", z_3, "USER]")), "[/USER]", J.concat("[", z_3, "/USER]")), "[MONOLOGUE]", J.concat("[", z_3, "MONOLOGUE]")), "[/MONOLOGUE]", J.concat("[", z_3, "/MONOLOGUE]")), "[ASSISTANT]", J.concat("[", z_3, "ASSISTANT]")), "[/ASSISTANT]", J.concat("[", z_3, "/ASSISTANT]")), "[TOOL_CALL]", J.concat("[", z_3, "TOOL_CALL]")), "[/TOOL_CALL]", J.concat("[", z_3, "/TOOL_CALL]")), "[TOOL_RESULT]", J.concat("[", z_3, "TOOL_RESULT]")), "[/TOOL_RESULT]", J.concat("[", z_3, "/TOOL_RESULT]"))));
    return out.join("");
  };
  tool_json_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_5 = k.caller;
    let tool_4 = p.length > 0 ? p[0] : "tool" in k ? k["tool"] : undefined;
    let t_6 = t_0;
    let params_7 = params_0;
    let props_8 = props_0;
    t_6 = (J.t((J.attr(tool_4, "function") !== undefined)) ? J.attr(tool_4, "function") : tool_4);
    params_7 = (J.t(((v) => J.t(v) ? J.attr(t_6, "parameters") : v)((J.attr(t_6, "parameters") !== undefined))) ? J.attr(t_6, "parameters") : ({}));
    props_8 = (J.t((J.attr(params_7, "properties") !== undefined)) ? J.attr(params_7, "properties") : params_7);
    out.push(J.str(J.concat("{\"name\": ", J.filter("tojson", J.attr(t_6, "name")), ", \"description\": ", J.filter("tojson", (J.t((J.attr(t_6, "description") !== undefined)) ? J.attr(t_6, "description") : "")), ", \"parameters\": {")));
    {
      let _items1 = J.iter(props_8);
      const _loop1 = J.loop(_items1);
      for (let _i1 = 0; _i1 < _items1.length; _i1++) {
        _loop1.index0 = _i1; const _it1 = _items1[_i1]; let arg_9 = _it1;
        let p_10 = p_0;
        p_10 = J.item(props_8, arg_9);
        out.push(J.str(J.concat(J.filter("tojson", arg_9), ": {\"type\": ", J.filter("tojson", (J.t(((v) => J.t(v) ? (J.attr(p_10, "type") !== undefined) : v)(J.test("mapping", p_10))) ? J.attr(p_10, "type") : "string")), "}", (J.t(!J.t(J.attr(_loop1, "last"))) ? ", " : ""))));
      }
    }
    out.push(J.str("}}"));
    return out.join("");
  };
  tools_section_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_12 = k.caller;
    let tools_11 = p.length > 0 ? p[0] : "tools" in k ? k["tools"] : undefined;
    let t0_13 = t0_0;
    let p0_14 = p0_0;
    let a0_15 = a0_0;
    t0_13 = (J.t((J.attr(J.item(tools_11, 0), "function") !== undefined)) ? J.attr(J.item(tools_11, 0), "function") : J.item(tools_11, 0));
    p0_14 = (J.t(((v) => J.t(v) ? J.attr(t0_13, "parameters") : v)((J.attr(t0_13, "parameters") !== undefined))) ? J.attr(t0_13, "parameters") : ({}));
    a0_15 = (J.t((J.attr(p0_14, "properties") !== undefined)) ? J.attr(p0_14, "properties") : p0_14);
    out.push(J.str("[TOOLS]\nYou have the following tools available:\n[\n"));
    {
      let _items2 = J.iter(tools_11);
      const _loop2 = J.loop(_items2);
      for (let _i2 = 0; _i2 < _items2.length; _i2++) {
        _loop2.index0 = _i2; const _it2 = _items2[_i2]; let tool_16 = _it2;
        out.push(J.str(J.concat(J.call(esc_0, J.call(tool_json_0, tool_16)), (J.t(!J.t(J.attr(_loop2, "last"))) ? ",\n" : ""))));
      }
    }
    out.push(J.str(J.concat("\n]\n\nTo use a tool, write a tool call in this format:\n[TOOL_CALL]\n{\"name\": <tool name>, \"arguments\": {<argument>: <value>, ...}}\n[/TOOL_CALL]\n\nExample:\n[TOOL_CALL]\n{\"name\": ", J.filter("tojson", J.attr(t0_13, "name")), ", \"arguments\": {")));
    {
      let _items3 = J.iter(a0_15);
      const _loop3 = J.loop(_items3);
      for (let _i3 = 0; _i3 < _items3.length; _i3++) {
        _loop3.index0 = _i3; const _it3 = _items3[_i3]; let arg_17 = _it3;
        out.push(J.str(J.concat(J.filter("tojson", arg_17), ": ", J.filter("tojson", J.concat("<", arg_17, ">")), (J.t(!J.t(J.attr(_loop3, "last"))) ? ", " : ""))));
      }
    }
    out.push(J.str("}}\n[/TOOL_CALL]\n\nThe result comes back in a [TOOL_RESULT] block. Then call another tool, or answer in [ASSISTANT]. You may think in [MONOLOGUE] before or after a call.\nOnly call the tools listed above, with exactly their arguments. Never write a [TOOL_RESULT] yourself. If no tool is needed, answer directly.\n[/TOOLS]"));
    return out.join("");
  };
  turn_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_20 = k.caller;
    let tag_18 = p.length > 0 ? p[0] : "tag" in k ? k["tag"] : undefined;
    let body_19 = p.length > 1 ? p[1] : "body" in k ? k["body"] : undefined;
    out.push(J.str(J.concat("[", tag_18, "]\n", body_19, "\n[/", tag_18, "]\n")));
    return out.join("");
  };
  out.push(J.str(bos_token_0));
  has_tools_0 = ((v) => J.t(v) ? tools_0 : v)((tools_0 !== undefined));
  if (J.t(((v) => J.t(v) ? ((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, 0), "role"), "system")))((J.eq(J.filter("length", messages_0), 0))) : v)(has_tools_0))) {
    out.push(J.str(J.call(turn_0, "SYSTEM", J.concat("You are quark, a helpful assistant made by Empero AI\n\n", J.call(tools_section_0, tools_0)))));
  }
  {
    let _items4 = J.iter(messages_0);
    const _loop4 = J.loop(_items4);
    for (let _i4 = 0; _i4 < _items4.length; _i4++) {
      _loop4.index0 = _i4; const _it4 = _items4[_i4]; let m_21 = _it4;
      let role_22 = role_0;
      let content_23 = content_0;
      let thought_24 = thought_0;
      role_22 = (J.t((J.eq(J.attr(m_21, "role"), "tool"))) ? "tool_result" : J.attr(m_21, "role"));
      if (J.t((!J.has(role_22, ["system", "user", "monologue", "assistant", "tool_call", "tool_result"])))) {
        out.push(J.str(J.call(J.raise_exception, J.concat("Unknown role ", J.attr(m_21, "role")))));
      }
      content_23 = J.filter("trim", (J.t(J.test("string", J.attr(m_21, "content"))) ? J.attr(m_21, "content") : ""));
      if (J.t(((v) => J.t(v) ? has_tools_0 : v)(((v) => J.t(v) ? J.attr(_loop4, "first") : v)((J.eq(role_22, "system")))))) {
        out.push(J.str(J.call(turn_0, "SYSTEM", J.concat((J.t(content_23) ? J.concat(J.call(esc_0, content_23), "\n\n") : ""), J.call(tools_section_0, tools_0)))));
      } else if (J.t((J.eq(role_22, "assistant")))) {
        thought_24 = J.filter("trim", (J.t(((v) => J.t(v) ? J.test("string", J.attr(m_21, "reasoning_content")) : v)((J.attr(m_21, "reasoning_content") !== undefined))) ? J.attr(m_21, "reasoning_content") : ""));
        if (J.t(thought_24)) {
          out.push(J.str(J.call(turn_0, "MONOLOGUE", J.call(esc_0, thought_24))));
        }
        if (J.t(((v) => J.t(v) ? J.attr(m_21, "tool_calls") : v)((J.attr(m_21, "tool_calls") !== undefined)))) {
          {
            let _items5 = J.iter(J.attr(m_21, "tool_calls"));
            const _loop5 = J.loop(_items5);
            for (let _i5 = 0; _i5 < _items5.length; _i5++) {
              _loop5.index0 = _i5; const _it5 = _items5[_i5]; let call_25 = _it5;
              let f_26 = f_0;
              let args_27 = args_0;
              f_26 = (J.t((J.attr(call_25, "function") !== undefined)) ? J.attr(call_25, "function") : call_25);
              args_27 = (J.t(J.test("string", J.attr(f_26, "arguments"))) ? J.attr(f_26, "arguments") : J.filter("tojson", J.attr(f_26, "arguments")));
              out.push(J.str(J.call(turn_0, "TOOL_CALL", J.concat("{\"name\": ", J.filter("tojson", J.attr(f_26, "name")), ", \"arguments\": ", args_27, "}"))));
            }
          }
          if (J.t(content_23)) {
            out.push(J.str(J.call(turn_0, "ASSISTANT", J.call(esc_0, content_23))));
          }
        } else {
          out.push(J.str(J.call(turn_0, "ASSISTANT", J.call(esc_0, content_23))));
        }
      } else {
        out.push(J.str(J.call(turn_0, J.filter("upper", role_22), J.call(esc_0, content_23))));
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str((J.t(((v) => J.t(v) ? enable_thinking_0 : v)((enable_thinking_0 !== undefined))) ? "[MONOLOGUE]\n" : "[ASSISTANT]\n")));
  }
  return out.join("");
}
