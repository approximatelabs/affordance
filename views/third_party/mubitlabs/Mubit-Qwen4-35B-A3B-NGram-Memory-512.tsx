// Converted from the chat template of MubitLabs/Mubit-Qwen4-35B-A3B-NGram-Memory-512 by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let render_content_0 = ctx["render_content"];
  let render_reasoning_0 = ctx["render_reasoning"];
  let render_tools_0 = ctx["render_tools"];
  let render_tool_calls_0 = ctx["render_tool_calls"];
  let enable_thinking_0 = ctx["enable_thinking"];
  let reasoning_effort_0 = ctx["reasoning_effort"];
  let effort_0 = ctx["effort"];
  let preserve_thinking_0 = ctx["preserve_thinking"];
  let order_0 = ctx["order"];
  let messages_0 = ctx["messages"];
  let ns_0 = ctx["ns"];
  let name_0 = ctx["name"];
  let arguments_0 = ctx["arguments"];
  let tools_0 = ctx["tools"] ?? null;
  let content_0 = ctx["content"];
  let cid_0 = ctx["cid"];
  let match_0 = ctx["match"];
  let role_0 = ctx["role"];
  let reasoning_0 = ctx["reasoning"];
  let think_completion_0 = ctx["think_completion"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  render_content_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_2 = k.caller;
    let content_1 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    if (J.t(J.test("string", content_1))) {
      out.push(J.str(content_1));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_1)) : v)(J.test("iterable", content_1)))) {
      {
        let _items1 = J.iter(content_1);
        const _loop1 = J.loop(_items1);
        for (let _i1 = 0; _i1 < _items1.length; _i1++) {
          _loop1.index0 = _i1; const _it1 = _items1[_i1]; let item_3 = _it1;
          if (J.t(J.test("string", item_3))) {
            out.push(J.str(item_3));
          } else if (J.t((J.eq(J.call(J.attr(item_3, "get"), "type"), "text")))) {
            out.push(J.str(J.filter("default", J.call(J.attr(item_3, "get"), "text", ""), "", true)));
          } else if (J.t((J.has(J.call(J.attr(item_3, "get"), "type"), ["image", "image_url"])))) {
            out.push(J.str("<|vision_start|><|image_pad|><|vision_end|>"));
          } else if (J.t((J.has(J.call(J.attr(item_3, "get"), "type"), ["video", "video_url"])))) {
            out.push(J.str("<|vision_start|><|video_pad|><|vision_end|>"));
          } else if (J.t((J.has(J.call(J.attr(item_3, "get"), "type"), ["audio", "audio_url"])))) {
            out.push(J.str("<|audio_start|><|audio_pad|><|audio_end|>"));
          } else {
            out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected content part type ", J.call(J.attr(item_3, "get"), "type"), ". Supported types are text, image, image_url, video, video_url, audio and audio_url."))));
          }
        }
      }
    } else if (J.t(!J.t((content_1 === null)))) {
      out.push(J.str(J.filter("tojson", content_1)));
    }
    return out.join("");
  };
  render_reasoning_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_5 = k.caller;
    let reasoning_4 = p.length > 0 ? p[0] : "reasoning" in k ? k["reasoning"] : undefined;
    if (J.t(J.test("string", reasoning_4))) {
      out.push(J.str(reasoning_4));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", reasoning_4)) : v)(J.test("iterable", reasoning_4)))) {
      {
        let _items2 = J.iter(reasoning_4);
        const _loop2 = J.loop(_items2);
        for (let _i2 = 0; _i2 < _items2.length; _i2++) {
          _loop2.index0 = _i2; const _it2 = _items2[_i2]; let item_6 = _it2;
          if (J.t(J.test("string", item_6))) {
            out.push(J.str(item_6));
          } else if (J.t((J.has(J.call(J.attr(item_6, "get"), "type"), [null, "text"])))) {
            out.push(J.str(J.filter("default", J.call(J.attr(item_6, "get"), "text", ""), "", true)));
          } else {
            out.push(J.str(J.filter("tojson", item_6)));
          }
        }
      }
    } else if (J.t(!J.t((reasoning_4 === null)))) {
      out.push(J.str(J.filter("tojson", reasoning_4)));
    }
    return out.join("");
  };
  render_tools_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_8 = k.caller;
    let tools_7 = p.length > 0 ? p[0] : "tools" in k ? k["tools"] : undefined;
    out.push(J.str("# Tools\n\nYou may call one or more functions to assist with the user query.\n\nYou are provided with function signatures within <tools></tools> XML tags:\n<tools>\n"));
    {
      let _items3 = J.iter(tools_7);
      const _loop3 = J.loop(_items3);
      for (let _i3 = 0; _i3 < _items3.length; _i3++) {
        _loop3.index0 = _i3; const _it3 = _items3[_i3]; let tool_9 = _it3;
        if (J.t(!J.t(J.test("mapping", tool_9)))) {
          out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected tool spec ", tool_9, ". Expected a function schema dict."))));
        } else if (J.t(((v) => J.t(v) ? (J.has("function", tool_9)) : v)((J.eq(J.call(J.attr(tool_9, "get"), "type"), "function"))))) {
          out.push(J.str(J.filter("tojson", tool_9)));
        } else if (J.t((J.has("function", tool_9)))) {
          out.push(J.str(J.filter("tojson", ({"type": "function", "function": J.item(tool_9, "function")}))));
        } else {
          out.push(J.str(J.filter("tojson", ({"type": "function", "function": tool_9}))));
        }
        out.push(J.str("\n"));
      }
    }
    out.push(J.str("</tools>\n\nIf you choose to call a function, use exactly this format:\n"), J.str("<tool_call>\n<function={function-name}>\n<parameter={parameter-name}>\n{parameter-value}\n</parameter>\n</function>\n</tool_call>"));
    return out.join("");
  };
  render_tool_calls_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_11 = k.caller;
    let tool_calls_10 = p.length > 0 ? p[0] : "tool_calls" in k ? k["tool_calls"] : undefined;
    {
      let _items4 = J.iter(tool_calls_10);
      const _loop4 = J.loop(_items4);
      for (let _i4 = 0; _i4 < _items4.length; _i4++) {
        _loop4.index0 = _i4; const _it4 = _items4[_i4]; let tool_call_12 = _it4;
        let name_13 = name_0;
        let arguments_14 = arguments_0;
        if (J.t(J.test("mapping", J.attr(tool_call_12, "function")))) {
          name_13 = J.call(J.attr(J.attr(tool_call_12, "function"), "get"), "name", "");
          arguments_14 = J.call(J.attr(J.attr(tool_call_12, "function"), "get"), "arguments");
        } else {
          name_13 = J.call(J.attr(tool_call_12, "get"), "name", "");
          arguments_14 = J.call(J.attr(tool_call_12, "get"), "arguments");
        }
        out.push(J.str(J.concat("<tool_call>\n<function=", name_13, ">\n")));
        if (J.t(J.test("mapping", arguments_14))) {
          {
            let _items5 = J.iter(J.filter("items", arguments_14));
            const _loop5 = J.loop(_items5);
            for (let _i5 = 0; _i5 < _items5.length; _i5++) {
              _loop5.index0 = _i5; const _it5 = _items5[_i5]; let [arg_name_15, arg_value_16] = J.unpack(_it5, 2);
              out.push(J.str(J.concat("<parameter=", (J.t(J.test("string", arg_name_15)) ? arg_name_15 : J.filter("tojson", arg_name_15)), ">\n")), J.str((J.t(J.test("string", arg_value_16)) ? arg_value_16 : J.filter("tojson", arg_value_16))), J.str("\n</parameter>\n"));
            }
          }
        } else if (J.t(((v) => J.t(v) ? ((v) => J.t(v) ? v : (!J.eq(J.filter("trim", arguments_14), "")))(!J.t(J.test("string", arguments_14))) : v)(!J.t((arguments_14 === null))))) {
          out.push(J.str(J.call(J.raise_exception, "Unexpected argument types. Expected dict.")));
        }
        out.push(J.str("</function>\n</tool_call>"));
      }
    }
    return out.join("");
  };
  enable_thinking_0 = J.filter("default", enable_thinking_0, null);
  if (J.t(((v) => J.t(v) ? !J.t(J.test("boolean", enable_thinking_0)) : v)(!J.t((enable_thinking_0 === null))))) {
    out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected enable_thinking ", enable_thinking_0, ". Expected true, false or none."))));
  }
  reasoning_effort_0 = J.filter("default", reasoning_effort_0, null);
  if (J.t(((v) => J.t(v) ? (!J.has(reasoning_effort_0, ["xhigh", "high", "low", "off"])) : v)(!J.t((reasoning_effort_0 === null))))) {
    out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected reasoning effort ", reasoning_effort_0, ". Supported efforts are xhigh, high, low and off."))));
  }
  if (J.t((enable_thinking_0 === null))) {
    effort_0 = (J.t(!J.t((reasoning_effort_0 === null))) ? reasoning_effort_0 : "high");
  } else if (J.t(enable_thinking_0)) {
    if (J.t((J.eq(reasoning_effort_0, "off")))) {
      out.push(J.str(J.call(J.raise_exception, "Conflicting thinking settings: enable_thinking=true with reasoning_effort=off.")));
    }
    effort_0 = (J.t(!J.t((reasoning_effort_0 === null))) ? reasoning_effort_0 : "high");
  } else {
    if (J.t(((v) => J.t(v) ? (!J.eq(reasoning_effort_0, "off")) : v)(!J.t((reasoning_effort_0 === null))))) {
      out.push(J.str(J.call(J.raise_exception, J.concat("Conflicting thinking settings: enable_thinking=false with reasoning_effort=", reasoning_effort_0, "."))));
    }
    effort_0 = "off";
  }
  preserve_thinking_0 = J.filter("default", preserve_thinking_0, true);
  if (J.t(((v) => J.t(v) ? !J.t(J.test("boolean", preserve_thinking_0)) : v)(!J.t((preserve_thinking_0 === null))))) {
    out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected preserve_thinking ", preserve_thinking_0, ". Expected true, false or none."))));
  }
  preserve_thinking_0 = (J.t((preserve_thinking_0 === null)) ? true : preserve_thinking_0);
  out.push(J.str(J.add(J.add(J.add("<|im_start|>system\n", "Reasoning effort is set to "), effort_0), ".")));
  if (J.t(tools_0)) {
    out.push(J.str("\n\n"), J.str(J.call(render_tools_0, tools_0)));
  }
  out.push(J.str("<|im_end|>\n"));
  order_0 = J.call(J.namespace, J.kw({"messages": [], "call_ids": [], "pending": [], "unresolved": false}));
  {
    let _items6 = J.iter(J.add(messages_0, [null]));
    const _loop6 = J.loop(_items6);
    for (let _i6 = 0; _i6 < _items6.length; _i6++) {
      _loop6.index0 = _i6; const _it6 = _items6[_i6]; let message_17 = _it6;
      let content_18 = content_0;
      let cid_19 = cid_0;
      let match_20 = match_0;
      if (J.t(((v) => J.t(v) ? v : (!J.eq(J.call(J.attr(message_17, "get"), "role"), "tool")))((message_17 === null)))) {
        if (J.t(!J.t(J.attr(order_0, "unresolved")))) {
          J.setattr(order_0, "pending", J.filter("sort", J.attr(order_0, "pending"), J.kw({"attribute": "position"})));
        }
        {
          let _items7 = J.iter(J.attr(order_0, "pending"));
          const _loop7 = J.loop(_items7);
          for (let _i7 = 0; _i7 < _items7.length; _i7++) {
            _loop7.index0 = _i7; const _it7 = _items7[_i7]; let item_21 = _it7;
            J.setattr(order_0, "messages", J.add(J.attr(order_0, "messages"), [J.attr(item_21, "message")]));
          }
        }
        J.setattr(order_0, "pending", []);
        J.setattr(order_0, "unresolved", false);
        if (J.t(!J.t((message_17 === null)))) {
          if (J.t((J.eq(J.call(J.attr(message_17, "get"), "role"), "assistant")))) {
            J.setattr(order_0, "call_ids", []);
            {
              let _items8 = J.iter(((v) => J.t(v) ? v : [])(J.call(J.attr(message_17, "get"), "tool_calls")));
              const _loop8 = J.loop(_items8);
              for (let _i8 = 0; _i8 < _items8.length; _i8++) {
                _loop8.index0 = _i8; const _it8 = _items8[_i8]; let call_22 = _it8;
                if (J.t(((v) => J.t(v) ? !J.t((J.call(J.attr(call_22, "get"), "id") === null)) : v)(J.test("mapping", call_22)))) {
                  J.setattr(order_0, "call_ids", J.add(J.attr(order_0, "call_ids"), [J.filter("string", J.attr(call_22, "id"))]));
                }
              }
            }
          }
          J.setattr(order_0, "messages", J.add(J.attr(order_0, "messages"), [message_17]));
        }
      } else {
        content_18 = J.call(J.attr(message_17, "get"), "content");
        if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_18)) : v)(((v) => J.t(v) ? !J.t(J.test("string", content_18)) : v)(J.test("iterable", content_18))))) {
          {
            let _items9 = J.iter(content_18);
            const _loop9 = J.loop(_items9);
            for (let _i9 = 0; _i9 < _items9.length; _i9++) {
              _loop9.index0 = _i9; const _it9 = _items9[_i9]; let part_23 = _it9;
              if (J.t(((v) => J.t(v) ? ((v) => J.t(v) ? v : (!J.eq(J.call(J.attr(part_23, "get"), "type"), "text")))(!J.t(J.test("mapping", part_23))) : v)(!J.t(J.test("string", part_23))))) {
                J.setattr(order_0, "unresolved", true);
              }
            }
          }
        } else if (J.t(((v) => J.t(v) ? !J.t(J.test("string", content_18)) : v)(!J.t((content_18 === null))))) {
          J.setattr(order_0, "unresolved", true);
        }
        cid_19 = J.call(J.attr(message_17, "get"), "tool_call_id");
        match_20 = J.call(J.namespace, J.kw({"position": null}));
        {
          let _items10 = J.iter(J.attr(order_0, "call_ids"));
          const _loop10 = J.loop(_items10);
          for (let _i10 = 0; _i10 < _items10.length; _i10++) {
            _loop10.index0 = _i10; const _it10 = _items10[_i10]; let call_id_24 = _it10;
            if (J.t(((v) => J.t(v) ? (J.attr(match_20, "position") === null) : v)(((v) => J.t(v) ? (J.eq(call_id_24, J.filter("string", cid_19))) : v)(!J.t((cid_19 === null)))))) {
              J.setattr(match_20, "position", J.attr(_loop10, "index0"));
            }
          }
        }
        if (J.t((J.attr(match_20, "position") === null))) {
          J.setattr(order_0, "unresolved", true);
        }
        J.setattr(order_0, "pending", J.add(J.attr(order_0, "pending"), [({"position": J.attr(match_20, "position"), "message": message_17})]));
      }
    }
  }
  messages_0 = J.attr(order_0, "messages");
  ns_0 = J.call(J.namespace, J.kw({"last_user": J.neg(1)}));
  if (J.t(!J.t(preserve_thinking_0))) {
    {
      let _items11 = J.iter(messages_0);
      const _loop11 = J.loop(_items11);
      for (let _i11 = 0; _i11 < _items11.length; _i11++) {
        _loop11.index0 = _i11; const _it11 = _items11[_i11]; let message_25 = _it11;
        if (J.t((J.eq(J.call(J.attr(message_25, "get"), "role"), "user")))) {
          J.setattr(ns_0, "last_user", J.attr(_loop11, "index0"));
        }
      }
    }
  }
  {
    let _items12 = J.iter(messages_0);
    const _loop12 = J.loop(_items12);
    for (let _i12 = 0; _i12 < _items12.length; _i12++) {
      _loop12.index0 = _i12; const _it12 = _items12[_i12]; let message_26 = _it12;
      let role_27 = role_0;
      let reasoning_28 = reasoning_0;
      let content_29 = content_0;
      let think_completion_30 = think_completion_0;
      role_27 = (J.t((J.eq(J.call(J.attr(message_26, "get"), "role"), "developer"))) ? "system" : J.call(J.attr(message_26, "get"), "role"));
      if (J.t((J.has(role_27, ["system", "user"])))) {
        out.push(J.str(J.add(J.add(J.add(J.add("<|im_start|>", role_27), "\n"), J.call(render_content_0, J.call(J.attr(message_26, "get"), "content"))), "<|im_end|>\n")));
      } else if (J.t((J.eq(role_27, "assistant")))) {
        if (J.t(((v) => J.t(v) ? (J.lt(J.attr(_loop12, "index0"), J.attr(ns_0, "last_user"))) : v)(!J.t(preserve_thinking_0)))) {
          reasoning_28 = "";
        } else if (J.t((J.has("reasoning_content", message_26)))) {
          reasoning_28 = J.filter("trim", J.call(render_reasoning_0, J.item(message_26, "reasoning_content")));
        } else if (J.t((J.has("reasoning", message_26)))) {
          reasoning_28 = J.filter("trim", J.call(render_reasoning_0, J.item(message_26, "reasoning")));
        } else {
          reasoning_28 = "";
        }
        content_29 = J.filter("trim", J.call(render_content_0, J.call(J.attr(message_26, "get"), "content")));
        out.push(J.str("<|im_start|>assistant\n<think>"));
        if (J.t(((v) => J.t(v) ? !J.t(reasoning_28) : v)((J.eq(effort_0, "off"))))) {
          out.push(J.str("</think>"));
          think_completion_30 = "";
        } else {
          think_completion_30 = J.add(reasoning_28, "</think>");
        }
        {
          out.push(J.str(J.add(think_completion_30, content_29)));
          if (J.t(J.call(J.attr(message_26, "get"), "tool_calls"))) {
            out.push(J.str(J.call(render_tool_calls_0, J.item(message_26, "tool_calls"))));
          }
          out.push(J.str("<|im_end|>"));
        }
        out.push(J.str("\n"));
      } else if (J.t((J.eq(role_27, "tool")))) {
        out.push(J.str(J.add(J.add("<|im_start|>tool\n", J.call(render_content_0, J.call(J.attr(message_26, "get"), "content"))), "\n<|im_end|>\n")));
      } else {
        out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected message role ", J.call(J.attr(message_26, "get"), "role"), ". Supported roles are system, developer, user, assistant and tool."))));
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|im_start|>assistant\n"), J.str("<think>"));
    if (J.t((J.eq(effort_0, "off")))) {
      out.push(J.str("</think>"));
    }
  }
  return out.join("");
}
