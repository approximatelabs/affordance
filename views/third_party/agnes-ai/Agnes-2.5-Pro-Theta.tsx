// Converted from the chat template of Agnes-AI/Agnes-2.5-Pro-Theta by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let open_turn_0 = ctx["open_turn"];
  let pictures_0 = ctx["pictures"];
  let clips_0 = ctx["clips"];
  let format_payload_0 = ctx["format_payload"];
  let thinking_directive_0 = ctx["thinking_directive"];
  let effort_level_0 = ctx["effort_level"];
  let content_0 = ctx["content"];
  let history_state_0 = ctx["history_state"];
  let add_vision_id_0 = ctx["add_vision_id"];
  let messages_0 = ctx["messages"];
  let enable_thinking_0 = ctx["enable_thinking"];
  let reasoning_effort_0 = ctx["reasoning_effort"];
  let tools_0 = ctx["tools"] ?? null;
  let index_0 = ctx["index"];
  let reasoning_content_0 = ctx["reasoning_content"];
  let preserve_thinking_0 = ctx["preserve_thinking"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  open_turn_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_2 = k.caller;
    let role_1 = p.length > 0 ? p[0] : "role" in k ? k["role"] : undefined;
    out.push(J.str(J.add(J.add("<|im_start|>", role_1), "\n")));
    return out.join("");
  };
  pictures_0 = J.call(J.namespace, J.kw({"value": 0}));
  clips_0 = J.call(J.namespace, J.kw({"value": 0}));
  format_payload_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_6 = k.caller;
    let content_3 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    let count_media_4 = p.length > 1 ? p[1] : "count_media" in k ? k["count_media"] : undefined;
    let system_payload_5 = p.length > 2 ? p[2] : "system_payload" in k ? k["system_payload"] : false;
    if (J.t(J.test("string", content_3))) {
      out.push(J.str(content_3));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_3)) : v)(J.test("iterable", content_3)))) {
      {
        let _items1 = J.iter(content_3);
        const _loop1 = J.loop(_items1);
        for (let _i1 = 0; _i1 < _items1.length; _i1++) {
          _loop1.index0 = _i1; const _it1 = _items1[_i1]; let item_7 = _it1;
          if (J.t(((v) => J.t(v) ? v : (J.eq(J.attr(item_7, "type"), "image")))(((v) => J.t(v) ? v : (J.has("image_url", item_7)))((J.has("image", item_7)))))) {
            if (J.t(system_payload_5)) {
              out.push(J.str(J.call(J.raise_exception, "System message cannot contain images.")));
            }
            if (J.t(count_media_4)) {
              J.setattr(pictures_0, "value", J.add(J.attr(pictures_0, "value"), 1));
            }
            if (J.t(add_vision_id_0)) {
              out.push(J.str(J.concat("Picture ", J.attr(pictures_0, "value"), ": ")));
            }
            out.push(J.str("<|vision_start|><|image_pad|><|vision_end|>"));
          } else if (J.t(((v) => J.t(v) ? v : (J.eq(J.attr(item_7, "type"), "video")))((J.has("video", item_7))))) {
            if (J.t(system_payload_5)) {
              out.push(J.str(J.call(J.raise_exception, "System message cannot contain videos.")));
            }
            if (J.t(count_media_4)) {
              J.setattr(clips_0, "value", J.add(J.attr(clips_0, "value"), 1));
            }
            if (J.t(add_vision_id_0)) {
              out.push(J.str(J.concat("Video ", J.attr(clips_0, "value"), ": ")));
            }
            out.push(J.str("<|vision_start|><|video_pad|><|vision_end|>"));
          } else if (J.t((J.has("text", item_7)))) {
            out.push(J.str(J.attr(item_7, "text")));
          } else {
            out.push(J.str(J.call(J.raise_exception, "Unexpected item type in content.")));
          }
        }
      }
    } else if (J.t(((v) => J.t(v) ? v : (content_3 === undefined))((content_3 === null)))) {
      out.push(J.str(""));
    } else {
      out.push(J.str(J.call(J.raise_exception, "Unexpected content type.")));
    }
    return out.join("");
  };
  if (J.t(!J.t(messages_0))) {
    out.push(J.str(J.call(J.raise_exception, "No messages provided.")));
  }
  thinking_directive_0 = "";
  if (J.t(((v) => J.t(v) ? v : J.test("true", enable_thinking_0))((enable_thinking_0 === undefined)))) {
    effort_level_0 = J.filter("default", reasoning_effort_0, "xhigh");
    if (J.t((!J.has(effort_level_0, ["xhigh", "medium", "low"])))) {
      out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected reasoning effort ", reasoning_effort_0, ". Supported types are xhigh (default), medium, and low."))));
    }
    if (J.t((J.eq(effort_level_0, "xhigh")))) {
      thinking_directive_0 = "Reasoning effort is set to xhigh. Please think carefully through the task, validate key assumptions, consider plausible alternatives, and prioritize correctness, consistency, and clarity in the final answer.";
    } else if (J.t((J.eq(effort_level_0, "low")))) {
      thinking_directive_0 = "Reasoning effort is set to low. Keep your thinking brief and focused, moving directly to the conclusion without unnecessary elaboration.";
    }
  }
  if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", tools_0)) : v)(((v) => J.t(v) ? J.test("iterable", tools_0) : v)(tools_0)))) {
    out.push(J.str(J.call(open_turn_0, "system")));
    if (J.t(thinking_directive_0)) {
      out.push(J.str(J.add(thinking_directive_0, "\n\n")));
    }
    out.push(J.str("# Tools\n\nYou have access to the following functions:\n\n<tools>"));
    {
      let _items2 = J.iter(tools_0);
      const _loop2 = J.loop(_items2);
      for (let _i2 = 0; _i2 < _items2.length; _i2++) {
        _loop2.index0 = _i2; const _it2 = _items2[_i2]; let tool_8 = _it2;
        out.push(J.str("\n"), J.str(J.filter("tojson", tool_8)));
      }
    }
    out.push(J.str("\n</tools>"), J.str("\n\nIf you choose to call a function ONLY reply in the following format with NO suffix:\n\n<tool_call>\n<function=example_function_name>\n<parameter=example_parameter_1>\nvalue_1\n</parameter>\n<parameter=example_parameter_2>\nThis is the value for the second parameter\nthat can span\nmultiple lines\n</parameter>\n</function>\n</tool_call>\n\n<IMPORTANT>\nReminder:\n- Function calls MUST follow the specified format: an inner <function=...></function> block must be nested within <tool_call></tool_call> XML tags\n- Required parameters MUST be specified\n- You may provide optional reasoning for your function call in natural language BEFORE the function call, but NOT after\n- If there is no function call available, answer the question like normal with your current knowledge and do not tell the user about function calls\n</IMPORTANT>"));
    if (J.t((J.eq(J.attr(J.item(messages_0, 0), "role"), "system")))) {
      content_0 = J.filter("trim", J.call(format_payload_0, J.attr(J.item(messages_0, 0), "content"), false, true));
      if (J.t(content_0)) {
        out.push(J.str(J.add("\n\n", content_0)));
      }
    }
    out.push(J.str("<|im_end|>\n"));
  } else {
    if (J.t((J.eq(J.attr(J.item(messages_0, 0), "role"), "system")))) {
      content_0 = J.filter("trim", J.call(format_payload_0, J.attr(J.item(messages_0, 0), "content"), false, true));
      if (J.t(content_0)) {
        out.push(J.str(J.add(J.add(J.add(J.call(open_turn_0, "system"), (J.t(thinking_directive_0) ? J.add(thinking_directive_0, "\n\n") : "")), content_0), "<|im_end|>\n")));
      } else if (J.t(thinking_directive_0)) {
        out.push(J.str(J.add(J.add(J.call(open_turn_0, "system"), thinking_directive_0), "<|im_end|>\n")));
      }
    } else if (J.t(thinking_directive_0)) {
      out.push(J.str(J.add(J.add(J.call(open_turn_0, "system"), thinking_directive_0), "<|im_end|>\n")));
    }
  }
  history_state_0 = J.call(J.namespace, J.kw({"searching_query": true, "query_position": J.sub(J.filter("length", messages_0), 1)}));
  {
    let _items3 = J.iter(J.slice(messages_0, undefined, undefined, J.neg(1)));
    const _loop3 = J.loop(_items3);
    for (let _i3 = 0; _i3 < _items3.length; _i3++) {
      _loop3.index0 = _i3; const _it3 = _items3[_i3]; let message_9 = _it3;
      let index_10 = index_0;
      let content_11 = content_0;
      index_10 = J.sub(J.sub(J.filter("length", messages_0), 1), J.attr(_loop3, "index0"));
      if (J.t(((v) => J.t(v) ? (J.eq(J.attr(message_9, "role"), "user")) : v)(J.attr(history_state_0, "searching_query")))) {
        content_11 = J.filter("trim", J.call(format_payload_0, J.attr(message_9, "content"), false));
        if (J.t(!J.t(((v) => J.t(v) ? J.call(J.attr(content_11, "endswith"), "</tool_response>") : v)(J.call(J.attr(content_11, "startswith"), "<tool_response>"))))) {
          J.setattr(history_state_0, "searching_query", false);
          J.setattr(history_state_0, "query_position", index_10);
        }
      }
    }
  }
  if (J.t(J.attr(history_state_0, "searching_query"))) {
    out.push(J.str(J.call(J.raise_exception, "No user query found in messages.")));
  }
  {
    let _items4 = J.iter(messages_0);
    const _loop4 = J.loop(_items4);
    for (let _i4 = 0; _i4 < _items4.length; _i4++) {
      _loop4.index0 = _i4; const _it4 = _items4[_i4]; let message_12 = _it4;
      let content_13 = content_0;
      let reasoning_content_14 = reasoning_content_0;
      content_13 = J.filter("trim", J.call(format_payload_0, J.attr(message_12, "content"), true));
      if (J.t((J.eq(J.attr(message_12, "role"), "system")))) {
        if (J.t(!J.t(J.attr(_loop4, "first")))) {
          out.push(J.str(J.call(J.raise_exception, "System message must be at the beginning.")));
        }
      } else if (J.t((J.eq(J.attr(message_12, "role"), "user")))) {
        out.push(J.str(J.add(J.add(J.add(J.call(open_turn_0, J.attr(message_12, "role")), content_13), "<|im_end|>"), "\n")));
      } else if (J.t((J.eq(J.attr(message_12, "role"), "assistant")))) {
        reasoning_content_14 = "";
        if (J.t(J.test("string", J.attr(message_12, "reasoning_content")))) {
          reasoning_content_14 = J.attr(message_12, "reasoning_content");
        }
        reasoning_content_14 = J.filter("trim", reasoning_content_14);
        if (J.t(((v) => J.t(v) ? v : (J.gt(J.attr(_loop4, "index0"), J.attr(history_state_0, "query_position"))))(((v) => J.t(v) ? v : J.test("true", preserve_thinking_0))((preserve_thinking_0 === undefined))))) {
          out.push(J.str(J.add(J.add(J.add(J.add(J.add("<|im_start|>", J.attr(message_12, "role")), "\n<think>\n"), reasoning_content_14), "\n</think>\n\n"), content_13)));
        } else {
          out.push(J.str(J.add(J.call(open_turn_0, J.attr(message_12, "role")), content_13)));
        }
        if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", J.attr(message_12, "tool_calls"))) : v)(((v) => J.t(v) ? J.test("iterable", J.attr(message_12, "tool_calls")) : v)(J.attr(message_12, "tool_calls"))))) {
          {
            let _items5 = J.iter(J.attr(message_12, "tool_calls"));
            const _loop5 = J.loop(_items5);
            for (let _i5 = 0; _i5 < _items5.length; _i5++) {
              _loop5.index0 = _i5; const _it5 = _items5[_i5]; let tool_call_15 = _it5;
              if (J.t((J.attr(tool_call_15, "function") !== undefined))) {
                tool_call_15 = J.attr(tool_call_15, "function");
              }
              if (J.t(J.attr(_loop5, "first"))) {
                if (J.t(J.filter("trim", content_13))) {
                  out.push(J.str(J.add(J.add("\n\n<tool_call>\n<function=", J.attr(tool_call_15, "name")), ">\n")));
                } else {
                  out.push(J.str(J.add(J.add("<tool_call>\n<function=", J.attr(tool_call_15, "name")), ">\n")));
                }
              } else {
                out.push(J.str(J.add(J.add("\n<tool_call>\n<function=", J.attr(tool_call_15, "name")), ">\n")));
              }
              if (J.t(((v) => J.t(v) ? (!J.eq(J.attr(tool_call_15, "arguments"), "")) : v)((J.attr(tool_call_15, "arguments") !== undefined)))) {
                {
                  let _items6 = J.iter(J.filter("items", J.attr(tool_call_15, "arguments")));
                  const _loop6 = J.loop(_items6);
                  for (let _i6 = 0; _i6 < _items6.length; _i6++) {
                    _loop6.index0 = _i6; const _it6 = _items6[_i6]; let [args_name_16, args_value_17] = J.unpack(_it6, 2);
                    out.push(J.str(J.add(J.add("<parameter=", args_name_16), ">\n")));
                    args_value_17 = (J.t(J.test("string", args_value_17)) ? J.filter("string", args_value_17) : J.filter("safe", J.filter("tojson", args_value_17)));
                    out.push(J.str(args_value_17), J.str("\n</parameter>\n"));
                  }
                }
              }
              out.push(J.str("</function>\n</tool_call>"));
            }
          }
        }
        out.push(J.str("<|im_end|>\n"));
      } else if (J.t((J.eq(J.attr(message_12, "role"), "tool")))) {
        if (J.t(((v) => J.t(v) ? (!J.eq(J.attr(J.attr(_loop4, "previtem"), "role"), "tool")) : v)(J.attr(_loop4, "previtem")))) {
          out.push(J.str("<|im_start|>user"));
        }
        out.push(J.str("\n<tool_response>\n"), J.str(content_13), J.str("\n</tool_response>"));
        if (J.t(((v) => J.t(v) ? (!J.eq(J.attr(J.attr(_loop4, "nextitem"), "role"), "tool")) : v)(!J.t(J.attr(_loop4, "last"))))) {
          out.push(J.str("<|im_end|>\n"));
        } else if (J.t(J.attr(_loop4, "last"))) {
          out.push(J.str("<|im_end|>\n"));
        }
      } else {
        out.push(J.str(J.call(J.raise_exception, "Unexpected message role.")));
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str(J.call(open_turn_0, "assistant")));
    if (J.t(((v) => J.t(v) ? J.test("false", enable_thinking_0) : v)((enable_thinking_0 !== undefined)))) {
      out.push(J.str("<think>\n\n</think>\n\n"));
    } else {
      out.push(J.str("<think>\n"));
    }
  }
  return out.join("");
}
