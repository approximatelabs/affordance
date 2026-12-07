// Converted from the chat template of Jackrong/Qwopus3.8-27B-Coder-Flash by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let image_count_0 = ctx["image_count"];
  let video_count_0 = ctx["video_count"];
  let render_content_0 = ctx["render_content"];
  let sysns_0 = ctx["sysns"];
  let num_sys_0 = ctx["num_sys"];
  let merged_system_0 = ctx["merged_system"];
  let reasoning_instructions_0 = ctx["reasoning_instructions"];
  let resolved_reasoning_effort_0 = ctx["resolved_reasoning_effort"];
  let ns_0 = ctx["ns"];
  let add_vision_id_0 = ctx["add_vision_id"];
  let messages_0 = ctx["messages"];
  let sys_content_0 = ctx["sys_content"];
  let enable_thinking_0 = ctx["enable_thinking"];
  let reasoning_effort_0 = ctx["reasoning_effort"];
  let tools_0 = ctx["tools"] ?? null;
  let index_0 = ctx["index"];
  let content_0 = ctx["content"];
  let reasoning_content_0 = ctx["reasoning_content"];
  let preserve_thinking_0 = ctx["preserve_thinking"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  image_count_0 = J.call(J.namespace, J.kw({"value": 0}));
  video_count_0 = J.call(J.namespace, J.kw({"value": 0}));
  render_content_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_4 = k.caller;
    let content_1 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    let do_vision_count_2 = p.length > 1 ? p[1] : "do_vision_count" in k ? k["do_vision_count"] : undefined;
    let is_system_content_3 = p.length > 2 ? p[2] : "is_system_content" in k ? k["is_system_content"] : false;
    if (J.t(J.test("string", content_1))) {
      out.push(J.str(content_1));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_1)) : v)(J.test("iterable", content_1)))) {
      {
        let _items1 = J.iter(content_1);
        const _loop1 = J.loop(_items1);
        for (let _i1 = 0; _i1 < _items1.length; _i1++) {
          _loop1.index0 = _i1; const _it1 = _items1[_i1]; let item_5 = _it1;
          if (J.t(((v) => J.t(v) ? v : (J.eq(J.attr(item_5, "type"), "image")))(((v) => J.t(v) ? v : (J.has("image_url", item_5)))((J.has("image", item_5)))))) {
            if (J.t(is_system_content_3)) {
              out.push(J.str(J.call(J.raise_exception, "System message cannot contain images.")));
            }
            if (J.t(do_vision_count_2)) {
              J.setattr(image_count_0, "value", J.add(J.attr(image_count_0, "value"), 1));
            }
            if (J.t(add_vision_id_0)) {
              out.push(J.str(J.concat("Picture ", J.attr(image_count_0, "value"), ": ")));
            }
            out.push(J.str("<|vision_start|><|image_pad|><|vision_end|>"));
          } else if (J.t(((v) => J.t(v) ? v : (J.eq(J.attr(item_5, "type"), "video")))((J.has("video", item_5))))) {
            if (J.t(is_system_content_3)) {
              out.push(J.str(J.call(J.raise_exception, "System message cannot contain videos.")));
            }
            if (J.t(do_vision_count_2)) {
              J.setattr(video_count_0, "value", J.add(J.attr(video_count_0, "value"), 1));
            }
            if (J.t(add_vision_id_0)) {
              out.push(J.str(J.concat("Video ", J.attr(video_count_0, "value"), ": ")));
            }
            out.push(J.str("<|vision_start|><|video_pad|><|vision_end|>"));
          } else if (J.t((J.has("text", item_5)))) {
            out.push(J.str(J.attr(item_5, "text")));
          } else {
            out.push(J.str(J.call(J.raise_exception, "Unexpected item type in content.")));
          }
        }
      }
    } else if (J.t(((v) => J.t(v) ? v : (content_1 === undefined))((content_1 === null)))) {
      out.push(J.str(""));
    } else {
      out.push(J.str(J.call(J.raise_exception, "Unexpected content type.")));
    }
    return out.join("");
  };
  if (J.t(!J.t(messages_0))) {
    out.push(J.str(J.call(J.raise_exception, "No messages provided.")));
  }
  sysns_0 = J.call(J.namespace, J.kw({"count": 0, "text": ""}));
  {
    let _items2 = J.iter(messages_0);
    const _loop2 = J.loop(_items2);
    for (let _i2 = 0; _i2 < _items2.length; _i2++) {
      _loop2.index0 = _i2; const _it2 = _items2[_i2]; let message_6 = _it2;
      let sys_content_7 = sys_content_0;
      if (J.t(((v) => J.t(v) ? ((v) => J.t(v) ? v : (J.eq(J.attr(message_6, "role"), "developer")))((J.eq(J.attr(message_6, "role"), "system"))) : v)((J.eq(J.attr(sysns_0, "count"), J.attr(_loop2, "index0")))))) {
        sys_content_7 = J.filter("trim", J.call(render_content_0, J.attr(message_6, "content"), false, true));
        if (J.t(sys_content_7)) {
          J.setattr(sysns_0, "text", J.add(J.add(J.attr(sysns_0, "text"), (J.t(J.attr(sysns_0, "text")) ? "\n" : "")), sys_content_7));
        }
        J.setattr(sysns_0, "count", J.add(J.attr(sysns_0, "count"), 1));
      }
    }
  }
  num_sys_0 = J.attr(sysns_0, "count");
  merged_system_0 = J.attr(sysns_0, "text");
  reasoning_instructions_0 = "";
  if (J.t(((v) => J.t(v) ? v : J.test("true", enable_thinking_0))((enable_thinking_0 === undefined)))) {
    resolved_reasoning_effort_0 = J.filter("default", reasoning_effort_0, "xhigh");
    if (J.t((J.eq(resolved_reasoning_effort_0, "high")))) {
      resolved_reasoning_effort_0 = "xhigh";
    }
    if (J.t((!J.has(resolved_reasoning_effort_0, ["xhigh", "medium", "low"])))) {
      out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected reasoning effort ", reasoning_effort_0, ". Supported types are xhigh (default), medium, and low."))));
    }
    if (J.t((J.eq(resolved_reasoning_effort_0, "xhigh")))) {
      reasoning_instructions_0 = "Reasoning effort is set to xhigh. Please think carefully through the task, validate key assumptions, consider plausible alternatives, and prioritize correctness, consistency, and clarity in the final answer.";
    } else if (J.t((J.eq(resolved_reasoning_effort_0, "low")))) {
      reasoning_instructions_0 = "Reasoning effort is set to low. Keep your thinking brief and focused, moving directly to the conclusion without unnecessary elaboration.";
    }
  }
  if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", tools_0)) : v)(((v) => J.t(v) ? J.test("iterable", tools_0) : v)(tools_0)))) {
    out.push(J.str("<|im_start|>system\n"));
    if (J.t(reasoning_instructions_0)) {
      out.push(J.str(J.add(reasoning_instructions_0, "\n\n")));
    }
    out.push(J.str("# Tools\n\nYou have access to the following functions:\n\n<tools>"));
    {
      let _items3 = J.iter(tools_0);
      const _loop3 = J.loop(_items3);
      for (let _i3 = 0; _i3 < _items3.length; _i3++) {
        _loop3.index0 = _i3; const _it3 = _items3[_i3]; let tool_8 = _it3;
        out.push(J.str("\n"), J.str(J.filter("tojson", tool_8)));
      }
    }
    out.push(J.str("\n</tools>"), J.str("\n\nIf you choose to call a function ONLY reply in the following format with NO suffix:\n\n<tool_call>\n<function=example_function_name>\n<parameter=example_parameter_1>\nvalue_1\n</parameter>\n<parameter=example_parameter_2>\nThis is the value for the second parameter\nthat can span\nmultiple lines\n</parameter>\n</function>\n</tool_call>\n\n<IMPORTANT>\nReminder:\n- Function calls MUST follow the specified format: an inner <function=...></function> block must be nested within <tool_call></tool_call> XML tags\n- Required parameters MUST be specified\n- You may provide optional reasoning for your function call in natural language BEFORE the function call, but NOT after\n- If there is no function call available, answer the question like normal with your current knowledge and do not tell the user about function calls\n</IMPORTANT>"));
    if (J.t(merged_system_0)) {
      out.push(J.str(J.add("\n\n", merged_system_0)));
    }
    out.push(J.str("<|im_end|>\n"));
  } else {
    if (J.t(merged_system_0)) {
      out.push(J.str(J.add(J.add(J.add("<|im_start|>system\n", (J.t(reasoning_instructions_0) ? J.add(reasoning_instructions_0, "\n\n") : "")), merged_system_0), "<|im_end|>\n")));
    } else if (J.t(reasoning_instructions_0)) {
      out.push(J.str(J.add(J.add("<|im_start|>system\n", reasoning_instructions_0), "<|im_end|>\n")));
    }
  }
  ns_0 = J.call(J.namespace, J.kw({"multi_step_tool": true, "last_query_index": J.sub(J.filter("length", messages_0), 1)}));
  {
    let _items4 = J.iter(J.slice(messages_0, undefined, undefined, J.neg(1)));
    const _loop4 = J.loop(_items4);
    for (let _i4 = 0; _i4 < _items4.length; _i4++) {
      _loop4.index0 = _i4; const _it4 = _items4[_i4]; let message_9 = _it4;
      let index_10 = index_0;
      let content_11 = content_0;
      index_10 = J.sub(J.sub(J.filter("length", messages_0), 1), J.attr(_loop4, "index0"));
      if (J.t(((v) => J.t(v) ? (J.eq(J.attr(message_9, "role"), "user")) : v)(J.attr(ns_0, "multi_step_tool")))) {
        content_11 = J.filter("trim", J.call(render_content_0, J.attr(message_9, "content"), false));
        if (J.t(!J.t(((v) => J.t(v) ? J.call(J.attr(content_11, "endswith"), "</tool_response>") : v)(J.call(J.attr(content_11, "startswith"), "<tool_response>"))))) {
          J.setattr(ns_0, "multi_step_tool", false);
          J.setattr(ns_0, "last_query_index", index_10);
        }
      }
    }
  }
  {
    let _items5 = J.iter(messages_0);
    const _loop5 = J.loop(_items5);
    for (let _i5 = 0; _i5 < _items5.length; _i5++) {
      _loop5.index0 = _i5; const _it5 = _items5[_i5]; let message_12 = _it5;
      let content_13 = content_0;
      let reasoning_content_14 = reasoning_content_0;
      if (J.t((J.ge(J.attr(_loop5, "index0"), num_sys_0)))) {
        content_13 = J.filter("trim", J.call(render_content_0, J.attr(message_12, "content"), true));
        if (J.t(((v) => J.t(v) ? v : (J.eq(J.attr(message_12, "role"), "developer")))((J.eq(J.attr(message_12, "role"), "system"))))) {
          out.push(J.str(J.call(J.raise_exception, "System message must be at the beginning.")));
        } else if (J.t((J.eq(J.attr(message_12, "role"), "user")))) {
          out.push(J.str(J.add(J.add(J.add(J.add(J.add("<|im_start|>", J.attr(message_12, "role")), "\n"), content_13), "<|im_end|>"), "\n")));
        } else if (J.t((J.eq(J.attr(message_12, "role"), "assistant")))) {
          reasoning_content_14 = "";
          if (J.t(J.test("string", J.attr(message_12, "reasoning_content")))) {
            reasoning_content_14 = J.attr(message_12, "reasoning_content");
          }
          reasoning_content_14 = J.filter("trim", reasoning_content_14);
          if (J.t(((v) => J.t(v) ? v : (J.gt(J.attr(_loop5, "index0"), J.attr(ns_0, "last_query_index"))))(((v) => J.t(v) ? v : J.test("true", preserve_thinking_0))((preserve_thinking_0 === undefined))))) {
            out.push(J.str(J.add(J.add(J.add(J.add(J.add("<|im_start|>", J.attr(message_12, "role")), "\n<think>\n"), reasoning_content_14), "\n</think>\n\n"), content_13)));
          } else {
            out.push(J.str(J.add(J.add(J.add("<|im_start|>", J.attr(message_12, "role")), "\n"), content_13)));
          }
          if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", J.attr(message_12, "tool_calls"))) : v)(((v) => J.t(v) ? J.test("iterable", J.attr(message_12, "tool_calls")) : v)(J.attr(message_12, "tool_calls"))))) {
            {
              let _items6 = J.iter(J.attr(message_12, "tool_calls"));
              const _loop6 = J.loop(_items6);
              for (let _i6 = 0; _i6 < _items6.length; _i6++) {
                _loop6.index0 = _i6; const _it6 = _items6[_i6]; let tool_call_15 = _it6;
                if (J.t((J.attr(tool_call_15, "function") !== undefined))) {
                  tool_call_15 = J.attr(tool_call_15, "function");
                }
                if (J.t(((v) => J.t(v) ? v : (J.attr(tool_call_15, "name") === null))(!J.t((J.attr(tool_call_15, "name") !== undefined))))) {
                  out.push(J.str(J.call(J.raise_exception, "Tool call is missing a function name.")));
                }
                if (J.t(J.attr(_loop6, "first"))) {
                  if (J.t(J.filter("trim", content_13))) {
                    out.push(J.str(J.add(J.add("\n\n<tool_call>\n<function=", J.attr(tool_call_15, "name")), ">\n")));
                  } else {
                    out.push(J.str(J.add(J.add("<tool_call>\n<function=", J.attr(tool_call_15, "name")), ">\n")));
                  }
                } else {
                  out.push(J.str(J.add(J.add("\n<tool_call>\n<function=", J.attr(tool_call_15, "name")), ">\n")));
                }
                if (J.t(J.test("mapping", J.attr(tool_call_15, "arguments")))) {
                  {
                    let _items7 = J.iter(J.filter("items", J.attr(tool_call_15, "arguments")));
                    const _loop7 = J.loop(_items7);
                    for (let _i7 = 0; _i7 < _items7.length; _i7++) {
                      _loop7.index0 = _i7; const _it7 = _items7[_i7]; let [args_name_16, args_value_17] = J.unpack(_it7, 2);
                      out.push(J.str(J.add(J.add("<parameter=", args_name_16), ">\n")));
                      args_value_17 = (J.t(J.test("string", args_value_17)) ? J.filter("string", args_value_17) : J.filter("safe", J.filter("tojson", args_value_17)));
                      out.push(J.str(args_value_17), J.str("\n</parameter>\n"));
                    }
                  }
                } else if (J.t(J.test("string", J.attr(tool_call_15, "arguments")))) {
                  if (J.t(J.filter("trim", J.attr(tool_call_15, "arguments")))) {
                    out.push(J.str(J.call(J.raise_exception, J.add(J.add("Tool call arguments for function \"", J.filter("string", J.attr(tool_call_15, "name"))), "\" were passed as a JSON string. Parse them into an object before calling apply_chat_template."))));
                  }
                } else if (J.t(((v) => J.t(v) ? !J.t((J.attr(tool_call_15, "arguments") === null)) : v)((J.attr(tool_call_15, "arguments") !== undefined)))) {
                  out.push(J.str(J.call(J.raise_exception, J.add(J.add("Tool call arguments for function \"", J.filter("string", J.attr(tool_call_15, "name"))), "\" must be an object/mapping or a JSON string."))));
                }
                out.push(J.str("</function>\n</tool_call>"));
              }
            }
          }
          out.push(J.str("<|im_end|>\n"));
        } else if (J.t((J.eq(J.attr(message_12, "role"), "tool")))) {
          if (J.t(((v) => J.t(v) ? (!J.eq(J.attr(J.attr(_loop5, "previtem"), "role"), "tool")) : v)(J.attr(_loop5, "previtem")))) {
            out.push(J.str("<|im_start|>user"));
          }
          out.push(J.str("\n<tool_response>\n"), J.str(content_13), J.str("\n</tool_response>"));
          if (J.t(((v) => J.t(v) ? (!J.eq(J.attr(J.attr(_loop5, "nextitem"), "role"), "tool")) : v)(!J.t(J.attr(_loop5, "last"))))) {
            out.push(J.str("<|im_end|>\n"));
          } else if (J.t(J.attr(_loop5, "last"))) {
            out.push(J.str("<|im_end|>\n"));
          }
        } else {
          out.push(J.str(J.call(J.raise_exception, "Unexpected message role.")));
        }
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|im_start|>assistant\n"));
    if (J.t(((v) => J.t(v) ? J.test("false", enable_thinking_0) : v)((enable_thinking_0 !== undefined)))) {
      out.push(J.str("<think>\n\n</think>\n\n"));
    } else {
      out.push(J.str("<think>\n"));
    }
  }
  return out.join("");
}
