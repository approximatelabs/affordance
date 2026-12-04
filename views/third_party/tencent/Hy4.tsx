// Converted from the chat template of tencent/Hy4 by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let HYTK_0 = ctx["HYTK"];
  let hy_start_token_0 = ctx["hy_start_token"];
  let hy_middle_token_0 = ctx["hy_middle_token"];
  let hy_end_token_0 = ctx["hy_end_token"];
  let image_start_token_0 = ctx["image_start_token"];
  let image_pad_token_0 = ctx["image_pad_token"];
  let image_end_token_0 = ctx["image_end_token"];
  let video_start_token_0 = ctx["video_start_token"];
  let video_pad_token_0 = ctx["video_pad_token"];
  let video_end_token_0 = ctx["video_end_token"];
  let think_begin_token_0 = ctx["think_begin_token"];
  let think_end_token_0 = ctx["think_end_token"];
  let toolcalls_begin_token_0 = ctx["toolcalls_begin_token"];
  let toolcalls_end_token_0 = ctx["toolcalls_end_token"];
  let toolcall_begin_token_0 = ctx["toolcall_begin_token"];
  let toolcall_end_token_0 = ctx["toolcall_end_token"];
  let argkey_begin_token_0 = ctx["argkey_begin_token"];
  let argkey_end_token_0 = ctx["argkey_end_token"];
  let argvalue_begin_token_0 = ctx["argvalue_begin_token"];
  let argvalue_end_token_0 = ctx["argvalue_end_token"];
  let toolresponse_begin_token_0 = ctx["toolresponse_begin_token"];
  let toolresponse_end_token_0 = ctx["toolresponse_end_token"];
  let reasoning_mode_token_0 = ctx["reasoning_mode_token"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  let preserved_thinking_0 = ctx["preserved_thinking"];
  let reasoning_effort_0 = ctx["reasoning_effort"];
  let raw_last_assistant_0 = ctx["raw_last_assistant"];
  let add_vision_id_0 = ctx["add_vision_id"];
  let image_count_0 = ctx["image_count"];
  let video_count_0 = ctx["video_count"];
  let tool_to_json_0 = ctx["tool_to_json"];
  let render_content_0 = ctx["render_content"];
  let render_tools_prompt_0 = ctx["render_tools_prompt"];
  let render_tool_response_0 = ctx["render_tool_response"];
  let merged_ns_0 = ctx["merged_ns"];
  let merge_tool_responses_0 = ctx["merge_tool_responses"];
  let render_tool_responses_0 = ctx["render_tool_responses"];
  let __0 = ctx["_"];
  let normed_messages_0 = ctx["normed_messages"];
  let ns_0 = ctx["ns"];
  let last_ns_0 = ctx["last_ns"];
  let prev_ns_0 = ctx["prev_ns"];
  let tools_0 = ctx["tools"] ?? null;
  let fallback_strategy_0 = ctx["fallback_strategy"];
  let ns_tool_0 = ctx["ns_tool"];
  let tool_ns_0 = ctx["tool_ns"];
  let t_0 = ctx["t"];
  let content_0 = ctx["content"];
  let tools_ns_0 = ctx["tools_ns"];
  let is_search_output_0 = ctx["is_search_output"];
  let merge_ns_0 = ctx["merge_ns"];
  let order_ns_0 = ctx["order_ns"];
  let hit_ns_0 = ctx["hit_ns"];
  let message_id_0 = ctx["message_id"];
  let messages_0 = ctx["messages"];
  let content_body_0 = ctx["content_body"];
  let reasoning_text_0 = ctx["reasoning_text"];
  let ids_ns_0 = ctx["ids_ns"];
  let tool_call_id_0 = ctx["tool_call_id"];
  let func_0 = ctx["func"];
  let arguments_0 = ctx["arguments"];
  HYTK_0 = ":opensource";
  hy_start_token_0 = J.call(J.attr("<\uff5chy_start{}\uff5c>", "format"), HYTK_0);
  hy_middle_token_0 = J.call(J.attr("<\uff5chy_middle{}\uff5c>", "format"), HYTK_0);
  hy_end_token_0 = J.call(J.attr("<\uff5chy_end{}\uff5c>", "format"), HYTK_0);
  image_start_token_0 = J.call(J.attr("<\uff5chy_image\u2581start{}\uff5c>", "format"), HYTK_0);
  image_pad_token_0 = J.call(J.attr("<\uff5chy_image\u2581pad{}\uff5c>", "format"), HYTK_0);
  image_end_token_0 = J.call(J.attr("<\uff5chy_image\u2581end{}\uff5c>", "format"), HYTK_0);
  video_start_token_0 = J.call(J.attr("<\uff5chy_video\u2581start{}\uff5c>", "format"), HYTK_0);
  video_pad_token_0 = J.call(J.attr("<\uff5chy_video\u2581pad{}\uff5c>", "format"), HYTK_0);
  video_end_token_0 = J.call(J.attr("<\uff5chy_video\u2581end{}\uff5c>", "format"), HYTK_0);
  think_begin_token_0 = J.call(J.attr("<think{}>", "format"), HYTK_0);
  think_end_token_0 = J.call(J.attr("</think{}>", "format"), HYTK_0);
  toolcalls_begin_token_0 = J.call(J.attr("<tool_calls{}>", "format"), HYTK_0);
  toolcalls_end_token_0 = J.call(J.attr("</tool_calls{}>", "format"), HYTK_0);
  toolcall_begin_token_0 = J.call(J.attr("<tool_call{}>", "format"), HYTK_0);
  toolcall_end_token_0 = J.call(J.attr("</tool_call{}>", "format"), HYTK_0);
  argkey_begin_token_0 = J.call(J.attr("<arg_key{}>", "format"), HYTK_0);
  argkey_end_token_0 = J.call(J.attr("</arg_key{}>", "format"), HYTK_0);
  argvalue_begin_token_0 = J.call(J.attr("<arg_value{}>", "format"), HYTK_0);
  argvalue_end_token_0 = J.call(J.attr("</arg_value{}>", "format"), HYTK_0);
  toolresponse_begin_token_0 = J.call(J.attr("<tool_response{}>", "format"), HYTK_0);
  toolresponse_end_token_0 = J.call(J.attr("</tool_response{}>", "format"), HYTK_0);
  reasoning_mode_token_0 = J.call(J.attr("<\uff5creasoning_mode{}\uff5c>", "format"), HYTK_0);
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
  if (J.t(!J.t((reasoning_effort_0 !== undefined)))) {
    reasoning_effort_0 = "high";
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
  if (J.t(!J.t((add_vision_id_0 !== undefined)))) {
    add_vision_id_0 = false;
  }
  image_count_0 = J.call(J.namespace, J.kw({"value": 0}));
  video_count_0 = J.call(J.namespace, J.kw({"value": 0}));
  tool_to_json_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_2 = k.caller;
    let tool_1 = p.length > 0 ? p[0] : "tool" in k ? k["tool"] : undefined;
    let ns_tool_3 = ns_tool_0;
    ns_tool_3 = J.call(J.namespace, J.kw({"first": true}));
    out.push(J.str("{"));
    {
      let _items1 = J.iter(J.call(J.attr(tool_1, "items")));
      const _loop1 = J.loop(_items1);
      for (let _i1 = 0; _i1 < _items1.length; _i1++) {
        _loop1.index0 = _i1; const _it1 = _items1[_i1]; let [k_4, v_5] = J.unpack(_it1, 2);
        if (J.t(((v) => J.t(v) ? (!J.eq(k_4, "strict")) : v)((!J.eq(k_4, "defer_loading"))))) {
          if (J.t(!J.t(J.attr(ns_tool_3, "first")))) {
            out.push(J.str(", "));
          }
          J.setattr(ns_tool_3, "first", false);
          out.push(J.str(J.concat("\"", k_4, "\": ", J.filter("tojson", v_5, J.kw({"ensure_ascii": false})))));
        }
      }
    }
    out.push(J.str("}"));
    return out.join("");
  };
  render_content_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_9 = k.caller;
    let content_6 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    let do_vision_count_7 = p.length > 1 ? p[1] : "do_vision_count" in k ? k["do_vision_count"] : true;
    let is_system_content_8 = p.length > 2 ? p[2] : "is_system_content" in k ? k["is_system_content"] : false;
    if (J.t(J.test("string", content_6))) {
      out.push(J.str(content_6));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_6)) : v)(J.test("iterable", content_6)))) {
      {
        let _items2 = J.iter(content_6);
        const _loop2 = J.loop(_items2);
        for (let _i2 = 0; _i2 < _items2.length; _i2++) {
          _loop2.index0 = _i2; const _it2 = _items2[_i2]; let item_10 = _it2;
          if (J.t(((v) => J.t(v) ? (J.eq(J.attr(item_10, "type"), "text")) : v)(J.test("mapping", item_10)))) {
            out.push(J.str(J.attr(item_10, "text")));
          } else if (J.t(((v) => J.t(v) ? ((v) => J.t(v) ? v : (J.has(J.attr(item_10, "type"), ["image", "image_url"])))(((v) => J.t(v) ? v : (J.has("image_url", item_10)))((J.has("image", item_10)))) : v)(J.test("mapping", item_10)))) {
            if (J.t(is_system_content_8)) {
              out.push(J.str(J.call(J.raise_exception, "System message cannot contain images.")));
            }
            if (J.t(do_vision_count_7)) {
              J.setattr(image_count_0, "value", J.add(J.attr(image_count_0, "value"), 1));
            }
            if (J.t(add_vision_id_0)) {
              out.push(J.str(J.concat("Picture ", J.attr(image_count_0, "value"), ": ")));
            }
            out.push(J.str(J.concat(image_start_token_0, image_pad_token_0, image_end_token_0)));
          } else if (J.t(((v) => J.t(v) ? ((v) => J.t(v) ? v : (J.has(J.attr(item_10, "type"), ["video", "video_url"])))(((v) => J.t(v) ? v : (J.has("video_url", item_10)))((J.has("video", item_10)))) : v)(J.test("mapping", item_10)))) {
            if (J.t(is_system_content_8)) {
              out.push(J.str(J.call(J.raise_exception, "System message cannot contain videos.")));
            }
            if (J.t(do_vision_count_7)) {
              J.setattr(video_count_0, "value", J.add(J.attr(video_count_0, "value"), 1));
            }
            if (J.t(add_vision_id_0)) {
              out.push(J.str(J.concat("Video ", J.attr(video_count_0, "value"), ": ")));
            }
            out.push(J.str(J.concat(video_start_token_0, video_pad_token_0, video_end_token_0)));
          } else if (J.t(J.test("string", item_10))) {
            out.push(J.str(item_10));
          } else {
            out.push(J.str(J.filter("string", item_10)));
          }
        }
      }
    } else if (J.t((content_6 === null))) {
      out.push(J.str(""));
    } else {
      out.push(J.str(J.filter("string", content_6)));
    }
    return out.join("");
  };
  render_tools_prompt_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_11 = k.caller;
    let tool_ns_12 = tool_ns_0;
    out.push(J.str("# Tools\n\nYou may call one or more functions to assist with the user query."), J.str("\n\nYou are provided with function signatures within <tools></tools> XML tags:"), J.str("\n<tools>\n"));
    tool_ns_12 = J.call(J.namespace, J.kw({"first": true}));
    {
      let _items3 = J.iter(tools_0);
      const _loop3 = J.loop(_items3);
      for (let _i3 = 0; _i3 < _items3.length; _i3++) {
        _loop3.index0 = _i3; const _it3 = _items3[_i3]; let tool_13 = _it3;
        let t_14 = t_0;
        t_14 = (J.t(((v) => J.t(v) ? (J.has("function", tool_13)) : v)(J.test("mapping", tool_13))) ? J.item(tool_13, "function") : tool_13);
        if (J.t(((v) => J.t(v) ? v : !J.t(J.attr(t_14, "defer_loading")))(!J.t((J.attr(t_14, "defer_loading") !== undefined))))) {
          if (J.t(!J.t(J.attr(tool_ns_12, "first")))) {
            out.push(J.str("\n"));
          }
          J.setattr(tool_ns_12, "first", false);
          out.push(J.str(J.call(tool_to_json_0, t_14)));
        }
      }
    }
    out.push(J.str("\n</tools>\n\n"), J.str(J.concat("For function call returns, you should first print ", toolcalls_begin_token_0)), J.str("\nFor each function call, you should return object like:\n"), J.str(J.concat(toolcall_begin_token_0, "{function-name}")), J.str(J.concat(argkey_begin_token_0, "{arg-key-1}", argkey_end_token_0)), J.str(J.concat(argvalue_begin_token_0, "{arg-value-1}", argvalue_end_token_0)), J.str(J.concat(argkey_begin_token_0, "{arg-key-2}", argkey_end_token_0)), J.str(J.concat(argvalue_begin_token_0, "{arg-value-2}", argvalue_end_token_0)), J.str("..."), J.str(toolcall_end_token_0), J.str(J.concat("\nAt the end of function call returns, you should print ", toolcalls_end_token_0)));
    return out.join("");
  };
  render_tool_response_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_16 = k.caller;
    let message_15 = p.length > 0 ? p[0] : "message" in k ? k["message"] : undefined;
    let content_17 = content_0;
    let tools_ns_18 = tools_ns_0;
    content_17 = J.item(message_15, "content");
    out.push(J.str(toolresponse_begin_token_0));
    if (J.t(J.test("string", content_17))) {
      out.push(J.str(content_17));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_17)) : v)(J.test("iterable", content_17)))) {
      tools_ns_18 = J.call(J.namespace, J.kw({"open": false}));
      {
        let _items4 = J.iter(content_17);
        const _loop4 = J.loop(_items4);
        for (let _i4 = 0; _i4 < _items4.length; _i4++) {
          _loop4.index0 = _i4; const _it4 = _items4[_i4]; let item_19 = _it4;
          let is_search_output_20 = is_search_output_0;
          is_search_output_20 = ((v) => J.t(v) ? (J.eq(J.attr(item_19, "type"), "tool_search_output")) : v)(((v) => J.t(v) ? (J.attr(item_19, "type") !== undefined) : v)(J.test("mapping", item_19)));
          if (J.t(((v) => J.t(v) ? !J.t(J.attr(tools_ns_18, "open")) : v)(is_search_output_20))) {
            out.push(J.str("<tools>\n"));
            J.setattr(tools_ns_18, "open", true);
          } else if (J.t(((v) => J.t(v) ? J.attr(tools_ns_18, "open") : v)(!J.t(is_search_output_20)))) {
            out.push(J.str("</tools>"));
            J.setattr(tools_ns_18, "open", false);
          }
          if (J.t(is_search_output_20)) {
            if (J.t(((v) => J.t(v) ? J.test("iterable", J.attr(item_19, "tools")) : v)((J.attr(item_19, "tools") !== undefined)))) {
              {
                let _items5 = J.iter(J.attr(item_19, "tools"));
                const _loop5 = J.loop(_items5);
                for (let _i5 = 0; _i5 < _items5.length; _i5++) {
                  _loop5.index0 = _i5; const _it5 = _items5[_i5]; let tool_21 = _it5;
                  let t_22 = t_0;
                  t_22 = (J.t(((v) => J.t(v) ? (J.has("function", tool_21)) : v)(J.test("mapping", tool_21))) ? J.item(tool_21, "function") : tool_21);
                  out.push(J.str(J.concat(J.call(tool_to_json_0, t_22), "\n")));
                }
              }
            }
          } else if (J.t(((v) => J.t(v) ? (J.attr(item_19, "output") !== undefined) : v)(J.test("mapping", item_19)))) {
            out.push(J.str(J.call(render_content_0, J.attr(item_19, "output"))));
          } else {
            out.push(J.str(J.call(render_content_0, [item_19])));
          }
        }
      }
      if (J.t(J.attr(tools_ns_18, "open"))) {
        out.push(J.str("</tools>"));
      }
    } else {
      out.push(J.str(J.call(render_content_0, content_17)));
    }
    out.push(J.str(toolresponse_end_token_0));
    return out.join("");
  };
  merged_ns_0 = J.call(J.namespace, J.kw({"messages": []}));
  merge_tool_responses_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_24 = k.caller;
    let messages_23 = p.length > 0 ? p[0] : "messages" in k ? k["messages"] : undefined;
    let merge_ns_25 = merge_ns_0;
    merge_ns_25 = J.call(J.namespace, J.kw({"result": [], "cluster": []}));
    {
      let _items6 = J.iter(messages_23);
      const _loop6 = J.loop(_items6);
      for (let _i6 = 0; _i6 < _items6.length; _i6++) {
        _loop6.index0 = _i6; const _it6 = _items6[_i6]; let message_26 = _it6;
        if (J.t((J.eq(J.item(message_26, "role"), "tool")))) {
          J.setattr(merge_ns_25, "cluster", J.add(J.attr(merge_ns_25, "cluster"), [message_26]));
        } else {
          if (J.t(J.attr(merge_ns_25, "cluster"))) {
            J.setattr(merge_ns_25, "result", J.add(J.attr(merge_ns_25, "result"), [({"role": "tool", "content": J.attr(merge_ns_25, "cluster")})]));
            J.setattr(merge_ns_25, "cluster", []);
          }
          J.setattr(merge_ns_25, "result", J.add(J.attr(merge_ns_25, "result"), [message_26]));
        }
      }
    }
    if (J.t(J.attr(merge_ns_25, "cluster"))) {
      J.setattr(merge_ns_25, "result", J.add(J.attr(merge_ns_25, "result"), [({"role": "tool", "content": J.attr(merge_ns_25, "cluster")})]));
    }
    J.setattr(merged_ns_0, "messages", J.attr(merge_ns_25, "result"));
    return out.join("");
  };
  render_tool_responses_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_29 = k.caller;
    let tool_messages_27 = p.length > 0 ? p[0] : "tool_messages" in k ? k["tool_messages"] : undefined;
    let tool_call_ids_28 = p.length > 1 ? p[1] : "tool_call_ids" in k ? k["tool_call_ids"] : undefined;
    let order_ns_30 = order_ns_0;
    order_ns_30 = J.call(J.namespace, J.kw({"ordered": [], "matched": true}));
    if (J.t(((v) => J.t(v) ? (J.eq(J.filter("length", tool_call_ids_28), J.filter("length", tool_messages_27))) : v)(tool_call_ids_28))) {
      {
        let _items7 = J.iter(tool_call_ids_28);
        const _loop7 = J.loop(_items7);
        for (let _i7 = 0; _i7 < _items7.length; _i7++) {
          _loop7.index0 = _i7; const _it7 = _items7[_i7]; let tool_call_id_31 = _it7;
          let hit_ns_32 = hit_ns_0;
          hit_ns_32 = J.call(J.namespace, J.kw({"count": 0, "message": null}));
          {
            let _items8 = J.iter(tool_messages_27);
            const _loop8 = J.loop(_items8);
            for (let _i8 = 0; _i8 < _items8.length; _i8++) {
              _loop8.index0 = _i8; const _it8 = _items8[_i8]; let tool_message_33 = _it8;
              let message_id_34 = message_id_0;
              message_id_34 = (J.t((J.item(tool_message_33, "tool_call_id") !== undefined)) ? J.item(tool_message_33, "tool_call_id") : J.item(tool_message_33, "id"));
              if (J.t(((v) => J.t(v) ? (J.eq(message_id_34, tool_call_id_31)) : v)((message_id_34 !== undefined)))) {
                J.setattr(hit_ns_32, "count", J.add(J.attr(hit_ns_32, "count"), 1));
                J.setattr(hit_ns_32, "message", tool_message_33);
              }
            }
          }
          if (J.t((J.eq(J.attr(hit_ns_32, "count"), 1)))) {
            J.setattr(order_ns_30, "ordered", J.add(J.attr(order_ns_30, "ordered"), [J.attr(hit_ns_32, "message")]));
          } else {
            J.setattr(order_ns_30, "matched", false);
          }
        }
      }
    } else {
      J.setattr(order_ns_30, "matched", false);
    }
    {
      let _items9 = J.iter((J.t(J.attr(order_ns_30, "matched")) ? J.attr(order_ns_30, "ordered") : tool_messages_27));
      const _loop9 = J.loop(_items9);
      for (let _i9 = 0; _i9 < _items9.length; _i9++) {
        _loop9.index0 = _i9; const _it9 = _items9[_i9]; let tool_message_35 = _it9;
        out.push(J.str(J.call(render_tool_response_0, tool_message_35)));
      }
    }
    return out.join("");
  };
  __0 = J.call(merge_tool_responses_0, messages_0);
  normed_messages_0 = J.attr(merged_ns_0, "messages");
  ns_0 = J.call(J.namespace, J.kw({"last_user_index": J.neg(1), "has_leading_system": false}));
  if (J.t(((v) => J.t(v) ? (J.eq(J.attr(J.item(normed_messages_0, 0), "role"), "system")) : v)(normed_messages_0))) {
    J.setattr(ns_0, "has_leading_system", true);
  }
  {
    let _items10 = J.iter(normed_messages_0);
    const _loop10 = J.loop(_items10);
    for (let _i10 = 0; _i10 < _items10.length; _i10++) {
      _loop10.index0 = _i10; const _it10 = _items10[_i10]; let message_36 = _it10;
      if (J.t((J.eq(J.item(message_36, "role"), "user")))) {
        J.setattr(ns_0, "last_user_index", J.attr(_loop10, "index0"));
      }
    }
  }
  if (J.t(!J.t(J.attr(ns_0, "has_leading_system")))) {
    out.push(J.str(J.concat(hy_start_token_0, "system", hy_middle_token_0)));
    if (J.t(tools_0)) {
      out.push(J.str(J.call(render_tools_prompt_0)));
    }
    out.push(J.str(J.concat(reasoning_mode_token_0, "reasoning_effort:", reasoning_effort_0)), J.str(hy_end_token_0));
  }
  last_ns_0 = J.call(J.namespace, J.kw({"last_is_assistant": false}));
  prev_ns_0 = J.call(J.namespace, J.kw({"tool_call_ids": []}));
  {
    let _items11 = J.iter(normed_messages_0);
    const _loop11 = J.loop(_items11);
    for (let _i11 = 0; _i11 < _items11.length; _i11++) {
      _loop11.index0 = _i11; const _it11 = _items11[_i11]; let message_37 = _it11;
      let content_38 = content_0;
      let content_body_39 = content_body_0;
      let reasoning_text_40 = reasoning_text_0;
      let ids_ns_41 = ids_ns_0;
      if (J.t((J.eq(J.item(message_37, "role"), "system")))) {
        out.push(J.str(J.concat(hy_start_token_0, "system", hy_middle_token_0)));
        if (J.t(J.attr(_loop11, "first"))) {
          if (J.t(tools_0)) {
            out.push(J.str(J.call(render_tools_prompt_0)));
          }
          content_38 = J.call(render_content_0, J.item(message_37, "content"));
          if (J.t(((v) => J.t(v) ? content_38 : v)(tools_0))) {
            out.push(J.str("\n\n"));
          }
          out.push(J.str(content_38), J.str(J.concat(reasoning_mode_token_0, "reasoning_effort:", reasoning_effort_0)));
        } else {
          out.push(J.str(J.call(render_content_0, J.item(message_37, "content"))));
        }
        out.push(J.str(hy_end_token_0));
      } else if (J.t((J.eq(J.item(message_37, "role"), "user")))) {
        out.push(J.str(J.concat(hy_start_token_0, "user", hy_middle_token_0)), J.str(J.call(render_content_0, J.item(message_37, "content"))), J.str(hy_end_token_0));
      } else if (J.t((J.eq(J.item(message_37, "role"), "assistant")))) {
        content_body_39 = J.call(render_content_0, J.item(message_37, "content"));
        reasoning_text_40 = "";
        if (J.t(((v) => J.t(v) ? J.item(message_37, "reasoning") : v)(((v) => J.t(v) ? J.test("string", J.item(message_37, "reasoning")) : v)((J.item(message_37, "reasoning") !== undefined))))) {
          reasoning_text_40 = J.item(message_37, "reasoning");
        } else if (J.t(((v) => J.t(v) ? J.item(message_37, "reasoning_content") : v)(((v) => J.t(v) ? J.test("string", J.item(message_37, "reasoning_content")) : v)((J.item(message_37, "reasoning_content") !== undefined))))) {
          reasoning_text_40 = J.item(message_37, "reasoning_content");
        }
        if (J.t(((v) => J.t(v) ? reasoning_text_40 : v)(((v) => J.t(v) ? ((v) => J.t(v) ? v : (J.gt(J.attr(_loop11, "index0"), J.attr(ns_0, "last_user_index"))))(preserved_thinking_0) : v)((!J.eq(reasoning_effort_0, "no_think")))))) {
          content_38 = J.concat(think_begin_token_0, reasoning_text_40, think_end_token_0, content_body_39);
        } else {
          content_38 = J.concat(think_begin_token_0, think_end_token_0, content_body_39);
        }
        out.push(J.str(J.concat(hy_start_token_0, "assistant", hy_middle_token_0)));
        if (J.t(((v) => J.t(v) ? J.item(message_37, "tool_calls") : v)((J.item(message_37, "tool_calls") !== undefined)))) {
          ids_ns_41 = J.call(J.namespace, J.kw({"ids": [], "complete": true}));
          {
            let _items12 = J.iter(J.item(message_37, "tool_calls"));
            const _loop12 = J.loop(_items12);
            for (let _i12 = 0; _i12 < _items12.length; _i12++) {
              _loop12.index0 = _i12; const _it12 = _items12[_i12]; let tool_42 = _it12;
              let tool_call_id_43 = tool_call_id_0;
              tool_call_id_43 = (J.t(((v) => J.t(v) ? J.item(tool_42, "id") : v)((J.item(tool_42, "id") !== undefined))) ? J.item(tool_42, "id") : J.item(tool_42, "tool_call_id"));
              if (J.t(((v) => J.t(v) ? tool_call_id_43 : v)((tool_call_id_43 !== undefined)))) {
                J.setattr(ids_ns_41, "ids", J.add(J.attr(ids_ns_41, "ids"), [tool_call_id_43]));
              } else {
                J.setattr(ids_ns_41, "complete", false);
              }
            }
          }
          J.setattr(prev_ns_0, "tool_call_ids", (J.t(J.attr(ids_ns_41, "complete")) ? J.attr(ids_ns_41, "ids") : []));
          out.push(J.str(content_38), J.str(toolcalls_begin_token_0));
          {
            let _items13 = J.iter(J.item(message_37, "tool_calls"));
            const _loop13 = J.loop(_items13);
            for (let _i13 = 0; _i13 < _items13.length; _i13++) {
              _loop13.index0 = _i13; const _it13 = _items13[_i13]; let tool_44 = _it13;
              let func_45 = func_0;
              let arguments_46 = arguments_0;
              func_45 = (J.t(((v) => J.t(v) ? (J.has("function", tool_44)) : v)(J.test("mapping", tool_44))) ? J.item(tool_44, "function") : tool_44);
              arguments_46 = J.item(func_45, "arguments");
              out.push(J.str(J.concat(toolcall_begin_token_0, J.item(func_45, "name"))));
              {
                let _items14 = J.iter(J.call(J.attr(arguments_46, "items")));
                const _loop14 = J.loop(_items14);
                for (let _i14 = 0; _i14 < _items14.length; _i14++) {
                  _loop14.index0 = _i14; const _it14 = _items14[_i14]; let [key_47, value_48] = J.unpack(_it14, 2);
                  out.push(J.str(J.concat(argkey_begin_token_0, key_47, argkey_end_token_0)));
                  if (J.t(!J.t(J.test("string", value_48)))) {
                    value_48 = J.filter("tojson", value_48, J.kw({"ensure_ascii": false}));
                  }
                  out.push(J.str(J.concat(argvalue_begin_token_0, value_48, argvalue_end_token_0)));
                }
              }
              out.push(J.str(toolcall_end_token_0));
            }
          }
          out.push(J.str(toolcalls_end_token_0));
        } else {
          if (J.t(((v) => J.t(v) ? raw_last_assistant_0 : v)(J.attr(_loop11, "last")))) {
            out.push(J.str(content_body_39));
          } else {
            out.push(J.str(content_38));
          }
        }
        if (J.t(((v) => J.t(v) ? !J.t(((v) => J.t(v) ? (J.eq(fallback_strategy_0, "reasoning_toolcall_retry")) : v)(((v) => J.t(v) ? (fallback_strategy_0 !== undefined) : v)(J.attr(_loop11, "last")))) : v)(!J.t(((v) => J.t(v) ? raw_last_assistant_0 : v)(J.attr(_loop11, "last")))))) {
          out.push(J.str(hy_end_token_0));
        }
      } else if (J.t((J.eq(J.item(message_37, "role"), "tool")))) {
        out.push(J.str(J.concat(hy_start_token_0, "tool", hy_middle_token_0)), J.str(J.call(render_tool_responses_0, J.item(message_37, "content"), J.attr(prev_ns_0, "tool_call_ids"))), J.str(hy_end_token_0));
      } else {
        out.push(J.str(J.concat(hy_start_token_0, J.item(message_37, "role"), hy_middle_token_0)), J.str(J.call(render_content_0, J.item(message_37, "content"))), J.str(hy_end_token_0));
      }
      if (J.t(((v) => J.t(v) ? v : !J.t(((v) => J.t(v) ? J.item(message_37, "tool_calls") : v)((J.item(message_37, "tool_calls") !== undefined))))((!J.eq(J.item(message_37, "role"), "assistant"))))) {
        J.setattr(prev_ns_0, "tool_call_ids", []);
      }
      if (J.t(((v) => J.t(v) ? (J.eq(J.item(message_37, "role"), "assistant")) : v)(J.attr(_loop11, "last")))) {
        J.setattr(last_ns_0, "last_is_assistant", true);
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    if (J.t(!J.t(J.attr(last_ns_0, "last_is_assistant")))) {
      if (J.t((J.eq(reasoning_effort_0, "no_think")))) {
        out.push(J.str(J.concat(hy_start_token_0, "assistant", hy_middle_token_0, think_begin_token_0, think_end_token_0)));
      } else {
        out.push(J.str(J.concat(hy_start_token_0, "assistant", hy_middle_token_0, think_begin_token_0)));
      }
    }
  }
  return out.join("");
}
