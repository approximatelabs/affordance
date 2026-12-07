// Converted from the chat template of sarvamai/sarvam-105b-1711 by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let visible_text_0 = ctx["visible_text"];
  let assistant_reasoning_0 = ctx["assistant_reasoning"];
  let assistant_content_0 = ctx["assistant_content"];
  let next_assistant_has_reasoning_0 = ctx["next_assistant_has_reasoning"];
  let tools_0 = ctx["tools"] ?? null;
  let _c_0 = ctx["_c"];
  let ns_0 = ctx["ns"];
  let messages_0 = ctx["messages"];
  let reasoning_content_0 = ctx["reasoning_content"];
  let content_0 = ctx["content"];
  let enable_thinking_0 = ctx["enable_thinking"];
  let _args_0 = ctx["_args"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  out.push(J.str("[@BOS@]\n"));
  if (J.t(tools_0)) {
    out.push("<|start_of_turn|><|tool_declare|>\n<tools>\n");
    {
      let _items1 = J.iter(tools_0);
      const _loop1 = J.loop(_items1);
      for (let _i1 = 0; _i1 < _items1.length; _i1++) {
        _loop1.index0 = _i1; const _it1 = _items1[_i1]; let tool_1 = _it1;
        out.push(J.str(J.filter("tojson", tool_1, J.kw({"ensure_ascii": false}))), "\n");
      }
    }
    out.push("</tools>", J.str("<|end_of_turn|>\n"));
  }
  visible_text_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_3 = k.caller;
    let content_2 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    if (J.t(J.test("string", content_2))) {
      out.push(J.str(content_2));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_2)) : v)(J.test("iterable", content_2)))) {
      {
        let _items2 = J.iter(content_2);
        const _loop2 = J.loop(_items2);
        for (let _i2 = 0; _i2 < _items2.length; _i2++) {
          _loop2.index0 = _i2; const _it2 = _items2[_i2]; let item_4 = _it2;
          if (J.t(((v) => J.t(v) ? (J.eq(J.attr(item_4, "type"), "text")) : v)(J.test("mapping", item_4)))) {
            out.push(J.str(J.attr(item_4, "text")));
          } else if (J.t(J.test("string", item_4))) {
            out.push(J.str(item_4));
          }
        }
      }
    } else if (J.t((content_2 === null))) {
      out.push(J.str(""));
    } else {
      out.push(J.str(content_2));
    }
    return out.join("");
  };
  assistant_reasoning_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_6 = k.caller;
    let m_5 = p.length > 0 ? p[0] : "m" in k ? k["m"] : undefined;
    if (J.t(J.test("string", J.attr(m_5, "reasoning_content")))) {
      out.push(J.str(J.attr(m_5, "reasoning_content")));
    } else if (J.t((J.has("</think>", J.call(visible_text_0, J.attr(m_5, "content")))))) {
      out.push(J.str(J.call(J.attr(J.item(J.call(J.attr(J.call(J.attr(J.item(J.call(J.attr(J.call(visible_text_0, J.attr(m_5, "content")), "split"), "</think>"), 0), "rstrip"), "\n"), "split"), "<think>"), J.neg(1)), "lstrip"), "\n")));
    }
    return out.join("");
  };
  assistant_content_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_8 = k.caller;
    let m_7 = p.length > 0 ? p[0] : "m" in k ? k["m"] : undefined;
    let _c_9 = _c_0;
    _c_9 = J.call(visible_text_0, J.attr(m_7, "content"));
    if (J.t(((v) => J.t(v) ? (J.has("</think>", _c_9)) : v)(!J.t(J.test("string", J.attr(m_7, "reasoning_content")))))) {
      out.push(J.str(J.call(J.attr(J.item(J.call(J.attr(_c_9, "split"), "</think>"), J.neg(1)), "lstrip"), "\n")));
    } else {
      out.push(J.str(_c_9));
    }
    return out.join("");
  };
  next_assistant_has_reasoning_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_12 = k.caller;
    let messages_10 = p.length > 0 ? p[0] : "messages" in k ? k["messages"] : undefined;
    let idx_11 = p.length > 1 ? p[1] : "idx" in k ? k["idx"] : undefined;
    let ns_13 = ns_0;
    ns_13 = J.call(J.namespace, J.kw({"found": false, "done": false}));
    {
      let _items3 = J.iter(J.call(J.range, J.add(idx_11, 1), J.filter("length", messages_10)));
      const _loop3 = J.loop(_items3);
      for (let _i3 = 0; _i3 < _items3.length; _i3++) {
        _loop3.index0 = _i3; const _it3 = _items3[_i3]; let j_14 = _it3;
        if (J.t(((v) => J.t(v) ? (J.eq(J.attr(J.item(messages_10, j_14), "role"), "assistant")) : v)(!J.t(J.attr(ns_13, "done"))))) {
          J.setattr(ns_13, "done", true);
          if (J.t(J.filter("trim", J.call(assistant_reasoning_0, J.item(messages_10, j_14))))) {
            J.setattr(ns_13, "found", true);
          }
        }
      }
    }
    out.push(J.str((J.t(J.attr(ns_13, "found")) ? "true" : "")));
    return out.join("");
  };
  {
    let _items4 = J.iter(messages_0);
    const _loop4 = J.loop(_items4);
    for (let _i4 = 0; _i4 < _items4.length; _i4++) {
      _loop4.index0 = _i4; const _it4 = _items4[_i4]; let m_15 = _it4;
      let reasoning_content_16 = reasoning_content_0;
      let content_17 = content_0;
      if (J.t((J.eq(J.attr(m_15, "role"), "user")))) {
        out.push("<|start_of_turn|><|user|>\n", J.str(J.call(visible_text_0, J.attr(m_15, "content"))), J.str((J.t(((v) => J.t(v) ? !J.t(J.call(J.attr(J.call(visible_text_0, J.attr(m_15, "content")), "endswith"), "<|nothink|>")) : v)(((v) => J.t(v) ? !J.t(J.filter("trim", J.call(next_assistant_has_reasoning_0, messages_0, J.attr(_loop4, "index0")))) : v)(((v) => J.t(v) ? !J.t(enable_thinking_0) : v)((enable_thinking_0 !== undefined))))) ? "<|nothink|>" : "")), J.str("<|end_of_turn|>\n"));
      } else if (J.t((J.eq(J.attr(m_15, "role"), "assistant")))) {
        out.push(J.str("<|start_of_turn|><|assistant|>\n"));
        reasoning_content_16 = J.call(assistant_reasoning_0, m_15);
        content_17 = J.call(assistant_content_0, m_15);
        if (J.t(reasoning_content_16)) {
          out.push(J.str(J.add(J.add("<think>", J.call(J.attr(reasoning_content_16, "strip"))), "</think>")));
        } else {
          out.push(J.str("<think></think>"));
        }
        if (J.t(J.call(J.attr(content_17, "strip")))) {
          out.push(J.str(J.add("\n", J.call(J.attr(content_17, "strip")))));
        }
        if (J.t(J.attr(m_15, "tool_calls"))) {
          {
            let _items5 = J.iter(J.attr(m_15, "tool_calls"));
            const _loop5 = J.loop(_items5);
            for (let _i5 = 0; _i5 < _items5.length; _i5++) {
              _loop5.index0 = _i5; const _it5 = _items5[_i5]; let tc_18 = _it5;
              let _args_19 = _args_0;
              if (J.t(J.attr(tc_18, "function"))) {
                tc_18 = J.attr(tc_18, "function");
              }
              out.push(J.str(J.add("\n<tool_call>", J.attr(tc_18, "name"))), "\n");
              _args_19 = J.attr(tc_18, "arguments");
              {
                let _items6 = J.iter(J.call(J.attr(_args_19, "items")));
                const _loop6 = J.loop(_items6);
                for (let _i6 = 0; _i6 < _items6.length; _i6++) {
                  _loop6.index0 = _i6; const _it6 = _items6[_i6]; let [k_20, v_21] = J.unpack(_it6, 2);
                  out.push("<arg_key>", J.str(k_20), "</arg_key>\n<arg_value>", J.str((J.t(!J.t(J.test("string", v_21))) ? J.filter("tojson", v_21, J.kw({"ensure_ascii": false})) : v_21)), "</arg_value>\n");
                }
              }
              out.push("</tool_call>");
            }
          }
        }
        out.push(J.str("<|end_of_turn|>\n"));
      } else if (J.t((J.eq(J.attr(m_15, "role"), "tool")))) {
        if (J.t(J.test("string", J.attr(m_15, "content")))) {
          out.push(J.str("<|start_of_turn|><|observation|>\n"), J.str(J.attr(m_15, "content")), J.str("<|end_of_turn|>\n"));
        } else {
          {
            let _items7 = J.iter(J.attr(m_15, "content"));
            const _loop7 = J.loop(_items7);
            for (let _i7 = 0; _i7 < _items7.length; _i7++) {
              _loop7.index0 = _i7; const _it7 = _items7[_i7]; let tr_22 = _it7;
              out.push(J.str("<|start_of_turn|><|observation|>\n"), J.str((J.t((J.attr(tr_22, "output") !== undefined)) ? J.attr(tr_22, "output") : tr_22)), J.str("<|end_of_turn|>\n"));
            }
          }
        }
      } else if (J.t((J.eq(J.attr(m_15, "role"), "system")))) {
        out.push("<|start_of_turn|><|system|>\n", J.str(J.call(visible_text_0, J.attr(m_15, "content"))), J.str("<|end_of_turn|>\n"));
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|start_of_turn|><|assistant|>\n"), J.str((J.t(((v) => J.t(v) ? !J.t(enable_thinking_0) : v)((enable_thinking_0 !== undefined))) ? "<think></think>\n" : "")));
  }
  return out.join("");
}
