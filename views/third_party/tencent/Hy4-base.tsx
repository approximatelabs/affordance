// Converted from the chat template of tencent/Hy4-base by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let HYTK_0 = ctx["HYTK"];
  let image_start_token_0 = ctx["image_start_token"];
  let image_pad_token_0 = ctx["image_pad_token"];
  let image_end_token_0 = ctx["image_end_token"];
  let video_start_token_0 = ctx["video_start_token"];
  let video_pad_token_0 = ctx["video_pad_token"];
  let video_end_token_0 = ctx["video_end_token"];
  let image_count_0 = ctx["image_count"];
  let video_count_0 = ctx["video_count"];
  let render_message_0 = ctx["render_message"];
  let eos_token_0 = ctx["eos_token"];
  let bos_token_0 = ctx["bos_token"];
  let pad_token_0 = ctx["pad_token"];
  let user_token_0 = ctx["user_token"];
  let assistant_token_0 = ctx["assistant_token"];
  let think_begin_token_0 = ctx["think_begin_token"];
  let think_end_token_0 = ctx["think_end_token"];
  let toolcalls_begin_token_0 = ctx["toolcalls_begin_token"];
  let toolcalls_end_token_0 = ctx["toolcalls_end_token"];
  let toolcall_begin_token_0 = ctx["toolcall_begin_token"];
  let toolcall_end_token_0 = ctx["toolcall_end_token"];
  let toolsep_token_0 = ctx["toolsep_token"];
  let argkey_begin_token_0 = ctx["argkey_begin_token"];
  let argkey_end_token_0 = ctx["argkey_end_token"];
  let argvalue_begin_token_0 = ctx["argvalue_begin_token"];
  let argvalue_end_token_0 = ctx["argvalue_end_token"];
  let toolresponses_begin_token_0 = ctx["toolresponses_begin_token"];
  let toolresponses_end_token_0 = ctx["toolresponses_end_token"];
  let toolresponse_begin_token_0 = ctx["toolresponse_begin_token"];
  let toolresponse_end_token_0 = ctx["toolresponse_end_token"];
  let reasoning_mode_token_0 = ctx["reasoning_mode_token"];
  let no_think_token_0 = ctx["no_think_token"];
  let no_user_assistant_token_0 = ctx["no_user_assistant_token"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  let preserved_thinking_0 = ctx["preserved_thinking"];
  let is_training_0 = ctx["is_training"];
  let reasoning_effort_0 = ctx["reasoning_effort"];
  let raw_last_assistant_0 = ctx["raw_last_assistant"];
  let visible_text_0 = ctx["visible_text"];
  let ns_0 = ctx["ns"];
  let sp_ns_0 = ctx["sp_ns"];
  let prev_ns_0 = ctx["prev_ns"];
  let last_ns_0 = ctx["last_ns"];
  let add_vision_id_0 = ctx["add_vision_id"];
  let tools_0 = ctx["tools"] ?? null;
  let fallback_strategy_0 = ctx["fallback_strategy"];
  let messages_0 = ctx["messages"];
  let content_0 = ctx["content"];
  let arguments_0 = ctx["arguments"];
  HYTK_0 = ":opensource";
  image_start_token_0 = J.call(J.attr("<\uff5chy_image\u2581start{}\uff5c>", "format"), HYTK_0);
  image_pad_token_0 = J.call(J.attr("<\uff5chy_image\u2581pad{}\uff5c>", "format"), HYTK_0);
  image_end_token_0 = J.call(J.attr("<\uff5chy_image\u2581end{}\uff5c>", "format"), HYTK_0);
  video_start_token_0 = J.call(J.attr("<\uff5chy_video\u2581start{}\uff5c>", "format"), HYTK_0);
  video_pad_token_0 = J.call(J.attr("<\uff5chy_video\u2581pad{}\uff5c>", "format"), HYTK_0);
  video_end_token_0 = J.call(J.attr("<\uff5chy_video\u2581end{}\uff5c>", "format"), HYTK_0);
  image_count_0 = J.call(J.namespace, J.kw({"value": 0}));
  video_count_0 = J.call(J.namespace, J.kw({"value": 0}));
  render_message_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_3 = k.caller;
    let message_1 = p.length > 0 ? p[0] : "message" in k ? k["message"] : undefined;
    let do_vision_count_2 = p.length > 1 ? p[1] : "do_vision_count" in k ? k["do_vision_count"] : false;
    if (J.t(J.test("string", J.item(message_1, "content")))) {
      out.push(J.str(J.item(message_1, "content")));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", J.item(message_1, "content"))) : v)(J.test("iterable", J.item(message_1, "content"))))) {
      {
        let _items1 = J.iter(J.item(message_1, "content"));
        const _loop1 = J.loop(_items1);
        for (let _i1 = 0; _i1 < _items1.length; _i1++) {
          _loop1.index0 = _i1; const _it1 = _items1[_i1]; let item_4 = _it1;
          if (J.t(((v) => J.t(v) ? v : (J.eq(J.attr(item_4, "type"), "image")))(((v) => J.t(v) ? v : (J.has("image_url", item_4)))((J.has("image", item_4)))))) {
            if (J.t(do_vision_count_2)) {
              J.setattr(image_count_0, "value", J.add(J.attr(image_count_0, "value"), 1));
            }
            if (J.t(add_vision_id_0)) {
              out.push("Picture ", J.str(J.attr(image_count_0, "value")), ": ");
            }
            out.push(J.str(J.add(J.add(image_start_token_0, image_pad_token_0), image_end_token_0)));
          } else if (J.t(((v) => J.t(v) ? v : (J.eq(J.attr(item_4, "type"), "video")))((J.has("video", item_4))))) {
            if (J.t(do_vision_count_2)) {
              J.setattr(video_count_0, "value", J.add(J.attr(video_count_0, "value"), 1));
            }
            if (J.t(add_vision_id_0)) {
              out.push("Video ", J.str(J.attr(video_count_0, "value")), ": ");
            }
            out.push(J.str(J.add(J.add(video_start_token_0, video_pad_token_0), video_end_token_0)));
          } else if (J.t(((v) => J.t(v) ? (J.eq(J.attr(item_4, "type"), "text")) : v)(J.test("mapping", item_4)))) {
            out.push(J.str(J.attr(item_4, "text")));
          } else if (J.t(J.test("string", item_4))) {
            out.push(J.str(item_4));
          }
        }
      }
    } else if (J.t((J.item(message_1, "content") === null))) {
      out.push(J.str(""));
    } else {
      out.push(J.str(J.item(message_1, "content")));
    }
    return out.join("");
  };
  eos_token_0 = J.call(J.attr("<\uff5chy_eos{}\uff5c>", "format"), HYTK_0);
  bos_token_0 = J.call(J.attr("<\uff5chy_begin_of_sentence{}\uff5c>", "format"), HYTK_0);
  pad_token_0 = J.call(J.attr("<\uff5chy_pad{}\uff5c>", "format"), HYTK_0);
  user_token_0 = J.call(J.attr("<\uff5chy_User{}\uff5c>", "format"), HYTK_0);
  assistant_token_0 = J.call(J.attr("<\uff5chy_Assistant{}\uff5c>", "format"), HYTK_0);
  think_begin_token_0 = J.call(J.attr("<think{}>", "format"), HYTK_0);
  think_end_token_0 = J.call(J.attr("</think{}>", "format"), HYTK_0);
  toolcalls_begin_token_0 = J.call(J.attr("<tool_calls{}>", "format"), HYTK_0);
  toolcalls_end_token_0 = J.call(J.attr("</tool_calls{}>", "format"), HYTK_0);
  toolcall_begin_token_0 = J.call(J.attr("<tool_call{}>", "format"), HYTK_0);
  toolcall_end_token_0 = J.call(J.attr("</tool_call{}>", "format"), HYTK_0);
  toolsep_token_0 = J.call(J.attr("<tool_sep{}>", "format"), HYTK_0);
  argkey_begin_token_0 = J.call(J.attr("<arg_key{}>", "format"), HYTK_0);
  argkey_end_token_0 = J.call(J.attr("</arg_key{}>", "format"), HYTK_0);
  argvalue_begin_token_0 = J.call(J.attr("<arg_value{}>", "format"), HYTK_0);
  argvalue_end_token_0 = J.call(J.attr("</arg_value{}>", "format"), HYTK_0);
  toolresponses_begin_token_0 = J.call(J.attr("<tool_responses{}>", "format"), HYTK_0);
  toolresponses_end_token_0 = J.call(J.attr("</tool_responses{}>", "format"), HYTK_0);
  toolresponse_begin_token_0 = J.call(J.attr("<tool_response{}>", "format"), HYTK_0);
  toolresponse_end_token_0 = J.call(J.attr("</tool_response{}>", "format"), HYTK_0);
  reasoning_mode_token_0 = J.call(J.attr("<\uff5creasoning_mode{}\uff5c>", "format"), HYTK_0);
  no_think_token_0 = true;
  no_user_assistant_token_0 = true;
  if (J.t(no_think_token_0)) {
    think_begin_token_0 = "";
    think_end_token_0 = "";
  }
  if (J.t(no_user_assistant_token_0)) {
    user_token_0 = "";
    assistant_token_0 = "";
  }
  if (J.t(!J.t((add_generation_prompt_0 !== undefined)))) {
    add_generation_prompt_0 = false;
  }
  if (J.t(!J.t((preserved_thinking_0 !== undefined)))) {
    if (J.t(!J.t(tools_0))) {
      preserved_thinking_0 = false;
    } else {
      preserved_thinking_0 = true;
    }
  }
  if (J.t(!J.t((is_training_0 !== undefined)))) {
    is_training_0 = false;
  }
  if (J.t(((v) => J.t(v) ? v : (reasoning_effort_0 === null))(!J.t((reasoning_effort_0 !== undefined))))) {
    if (J.t(no_think_token_0)) {
      reasoning_effort_0 = "";
    } else {
      reasoning_effort_0 = "no_think";
    }
  } else if (J.t((!J.has(reasoning_effort_0, ["no_think", "high"])))) {
    if (J.t((reasoning_effort_0 === null))) {
      out.push(J.str(J.call(J.raise_exception, "reasoning_effort error : None, should be no_think/high")));
    } else {
      out.push(J.str(J.call(J.raise_exception, J.add(J.add("reasoning_effort error : ", reasoning_effort_0), ", should be no_think/high"))));
    }
  }
  if (J.t(((v) => J.t(v) ? (J.eq(fallback_strategy_0, "reasoning_toolcall_retry")) : v)((fallback_strategy_0 !== undefined)))) {
    reasoning_effort_0 = "high";
    add_generation_prompt_0 = false;
  }
  if (J.t(!J.t((raw_last_assistant_0 !== undefined)))) {
    raw_last_assistant_0 = false;
  }
  visible_text_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_6 = k.caller;
    let content_5 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    if (J.t(J.test("string", content_5))) {
      out.push(J.str(content_5));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_5)) : v)(J.test("iterable", content_5)))) {
      {
        let _items2 = J.iter(content_5);
        const _loop2 = J.loop(_items2);
        for (let _i2 = 0; _i2 < _items2.length; _i2++) {
          _loop2.index0 = _i2; const _it2 = _items2[_i2]; let item_7 = _it2;
          if (J.t(((v) => J.t(v) ? (J.eq(J.attr(item_7, "type"), "text")) : v)(J.test("mapping", item_7)))) {
            out.push(J.str(J.attr(item_7, "text")));
          } else if (J.t(J.test("string", item_7))) {
            out.push(J.str(item_7));
          }
        }
      }
    } else if (J.t((content_5 === null))) {
      out.push(J.str(""));
    } else {
      out.push(J.str(content_5));
    }
    return out.join("");
  };
  ns_0 = J.call(J.namespace, J.kw({"last_user_index": J.neg(1)}));
  sp_ns_0 = J.call(J.namespace, J.kw({"system_prompt": "", "is_first_sp": true}));
  {
    let _items3 = J.iter(messages_0);
    const _loop3 = J.loop(_items3);
    for (let _i3 = 0; _i3 < _items3.length; _i3++) {
      _loop3.index0 = _i3; const _it3 = _items3[_i3]; let message_8 = _it3;
      if (J.t((J.eq(J.item(message_8, "role"), "system")))) {
        J.setattr(sp_ns_0, "system_prompt", J.add(J.attr(sp_ns_0, "system_prompt"), J.call(render_message_0, message_8)));
      }
      if (J.t((J.eq(J.item(message_8, "role"), "user")))) {
        J.setattr(ns_0, "last_user_index", J.attr(_loop3, "index0"));
      }
    }
  }
  if (J.t(((v) => J.t(v) ? !J.t(tools_0) : v)(((v) => J.t(v) ? (!J.eq(reasoning_effort_0, "")) : v)(((v) => J.t(v) ? J.test("string", reasoning_effort_0) : v)((reasoning_effort_0 !== undefined)))))) {
    J.setattr(sp_ns_0, "system_prompt", J.add(J.add(J.add(J.attr(sp_ns_0, "system_prompt"), reasoning_mode_token_0), "reasoning_effort:"), reasoning_effort_0));
  }
  out.push(J.str(J.attr(sp_ns_0, "system_prompt")));
  if (J.t(tools_0)) {
    if (J.t((!J.eq(J.attr(sp_ns_0, "system_prompt"), "")))) {
      out.push(J.str("\n\n# Tools\n\nYou may call one or more functions to assist with the user query."));
    } else {
      out.push(J.str("# Tools\n\nYou may call one or more functions to assist with the user query."));
    }
    out.push(J.str("\n\nYou are provided with function signatures within <tools></tools> XML tags:"), J.str("\n<tools>\n"));
    {
      let _items4 = J.iter(tools_0);
      const _loop4 = J.loop(_items4);
      for (let _i4 = 0; _i4 < _items4.length; _i4++) {
        _loop4.index0 = _i4; const _it4 = _items4[_i4]; let tool_9 = _it4;
        if (J.t((J.gt(J.attr(_loop4, "index0"), 0)))) {
          out.push(J.str("\n"));
        }
        out.push(J.str(J.filter("tojson", tool_9)));
      }
    }
    out.push(J.str("\n</tools>\n\n"), J.str(J.add(J.add("For function call returns, you should first print ", toolcalls_begin_token_0), "\n")), J.str("For each function call, you should return object like:\n"), J.str(J.add(J.add(J.add(toolcall_begin_token_0, "{function-name}"), toolsep_token_0), "\n")), J.str(J.add(J.add(J.add(argkey_begin_token_0, "{arg-key-1}"), argkey_end_token_0), "\n")), J.str(J.add(J.add(J.add(argvalue_begin_token_0, "{arg-value-1}"), argvalue_end_token_0), "\n")), J.str(J.add(J.add(J.add(argkey_begin_token_0, "{arg-key-2}"), argkey_end_token_0), "\n")), J.str(J.add(J.add(J.add(argvalue_begin_token_0, "{arg-value-2}"), argvalue_end_token_0), "\n")), J.str("...\n"), J.str(J.add(toolcall_end_token_0, "\n")));
    if (J.t(((v) => J.t(v) ? (!J.eq(reasoning_effort_0, "")) : v)(((v) => J.t(v) ? J.test("string", reasoning_effort_0) : v)((reasoning_effort_0 !== undefined))))) {
      out.push(J.str(J.add(J.add(J.add(J.add("At the end of function call returns, you should print ", toolcalls_end_token_0), reasoning_mode_token_0), "reasoning_effort:"), reasoning_effort_0)));
    } else {
      out.push(J.str(J.add("At the end of function call returns, you should print ", toolcalls_end_token_0)));
    }
  }
  prev_ns_0 = J.call(J.namespace, J.kw({"is_tool": false, "is_tool_first": true}));
  last_ns_0 = J.call(J.namespace, J.kw({"last_is_assistant": false}));
  {
    let _items5 = J.iter(messages_0);
    const _loop5 = J.loop(_items5);
    for (let _i5 = 0; _i5 < _items5.length; _i5++) {
      _loop5.index0 = _i5; const _it5 = _items5[_i5]; let message_10 = _it5;
      let content_11 = content_0;
      if (J.t((J.eq(J.item(message_10, "role"), "user")))) {
        if (J.t(J.attr(prev_ns_0, "is_tool"))) {
          out.push(J.str(toolresponses_end_token_0));
        }
        out.push(J.str(J.add(user_token_0, J.call(render_message_0, message_10))));
        J.setattr(prev_ns_0, "is_tool", false);
      }
      if (J.t((J.eq(J.item(message_10, "role"), "assistant")))) {
        if (J.t(is_training_0)) {
          if (J.t(((v) => J.t(v) ? J.test("string", J.item(message_10, "reasoning_content")) : v)((J.has("reasoning_content", message_10))))) {
            content_11 = J.add(J.add(J.add(think_begin_token_0, J.item(message_10, "reasoning_content")), think_end_token_0), J.call(render_message_0, message_10));
          } else {
            content_11 = J.add(J.add(think_begin_token_0, think_end_token_0), J.call(render_message_0, message_10));
          }
        } else {
          if (J.t(((v) => J.t(v) ? J.test("string", J.item(message_10, "reasoning_content")) : v)(((v) => J.t(v) ? (J.has("reasoning_content", message_10)) : v)(((v) => J.t(v) ? v : (J.gt(J.attr(_loop5, "index0"), J.attr(ns_0, "last_user_index"))))(((v) => J.t(v) ? preserved_thinking_0 : v)((preserved_thinking_0 !== undefined))))))) {
            content_11 = J.add(J.add(J.add(think_begin_token_0, J.item(message_10, "reasoning_content")), think_end_token_0), J.call(render_message_0, message_10));
          } else {
            content_11 = J.add(J.add(think_begin_token_0, think_end_token_0), J.call(render_message_0, message_10));
          }
        }
        if (J.t(J.attr(prev_ns_0, "is_tool"))) {
          out.push(J.str(toolresponses_end_token_0));
        }
        out.push(J.str(assistant_token_0));
        if (J.t(((v) => J.t(v) ? J.item(message_10, "tool_calls") : v)((J.item(message_10, "tool_calls") !== undefined)))) {
          J.setattr(prev_ns_0, "is_tool_first", true);
          out.push(J.str(content_11), J.str(J.add(toolcalls_begin_token_0, "\n")));
          {
            let _items6 = J.iter(J.item(message_10, "tool_calls"));
            const _loop6 = J.loop(_items6);
            for (let _i6 = 0; _i6 < _items6.length; _i6++) {
              _loop6.index0 = _i6; const _it6 = _items6[_i6]; let tool_12 = _it6;
              let arguments_13 = arguments_0;
              arguments_13 = J.item(J.item(tool_12, "function"), "arguments");
              out.push(J.str(J.add(J.add(J.add(toolcall_begin_token_0, J.item(J.item(tool_12, "function"), "name")), toolsep_token_0), "\n")));
              {
                let _items7 = J.iter(J.call(J.attr(arguments_13, "items")));
                const _loop7 = J.loop(_items7);
                for (let _i7 = 0; _i7 < _items7.length; _i7++) {
                  _loop7.index0 = _i7; const _it7 = _items7[_i7]; let [key_14, value_15] = J.unpack(_it7, 2);
                  out.push(J.str(J.add(J.add(J.add(argkey_begin_token_0, key_14), argkey_end_token_0), "\n")));
                  if (J.t(!J.t(J.test("string", value_15)))) {
                    value_15 = J.filter("tojson", value_15, J.kw({"ensure_ascii": false}));
                  }
                  out.push(J.str(J.add(J.add(J.add(argvalue_begin_token_0, value_15), argvalue_end_token_0), "\n")));
                }
              }
              out.push(J.str(J.add(toolcall_end_token_0, "\n")));
            }
          }
          out.push(J.str(J.add(toolcalls_end_token_0, eos_token_0)));
        } else {
          if (J.t(((v) => J.t(v) ? raw_last_assistant_0 : v)(J.attr(_loop5, "last")))) {
            out.push(J.str(J.call(render_message_0, message_10)));
          } else if (J.t(((v) => J.t(v) ? v : is_training_0)(!J.t(J.attr(_loop5, "last"))))) {
            out.push(J.str(J.add(content_11, eos_token_0)));
          } else {
            out.push(J.str(content_11));
          }
        }
        J.setattr(prev_ns_0, "is_tool", false);
      }
      if (J.t((J.eq(J.item(message_10, "role"), "tool")))) {
        J.setattr(prev_ns_0, "is_tool", true);
        if (J.t(J.attr(prev_ns_0, "is_tool_first"))) {
          out.push(J.str(J.add(toolresponses_begin_token_0, "\n")));
          J.setattr(prev_ns_0, "is_tool_first", false);
        }
        out.push(J.str(J.add(J.add(J.add(J.add(J.add(toolresponse_begin_token_0, "\n"), J.call(render_message_0, message_10)), "\n"), toolresponse_end_token_0), "\n")));
      }
      if (J.t(((v) => J.t(v) ? (J.eq(J.item(message_10, "role"), "assistant")) : v)(J.attr(_loop5, "last")))) {
        J.setattr(last_ns_0, "last_is_assistant", true);
      }
    }
  }
  if (J.t(J.attr(prev_ns_0, "is_tool"))) {
    out.push(J.str(toolresponses_end_token_0));
  }
  if (J.t(add_generation_prompt_0)) {
    if (J.t(!J.t(J.attr(last_ns_0, "last_is_assistant")))) {
      if (J.t(((v) => J.t(v) ? (J.eq(reasoning_effort_0, "high")) : v)((reasoning_effort_0 !== undefined)))) {
        out.push(J.str(J.add(assistant_token_0, think_begin_token_0)));
      } else if (J.t(((v) => J.t(v) ? (J.eq(reasoning_effort_0, "no_think")) : v)((reasoning_effort_0 !== undefined)))) {
        out.push(J.str(J.add(J.add(assistant_token_0, think_begin_token_0), think_end_token_0)));
      } else {
        out.push(J.str(assistant_token_0));
      }
    }
  }
  return out.join("");
}
