// Converted from the chat template of baidu/ERNIE-4.5-VL-28B-A3B-Thinking by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let options_0 = ctx["options"];
  let thinking_enabled_0 = ctx["thinking_enabled"];
  let image_count_0 = ctx["image_count"];
  let video_count_0 = ctx["video_count"];
  let render_content_0 = ctx["render_content"];
  let build_messages_0 = ctx["build_messages"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  let sys_content_0 = ctx["sys_content"];
  let append_think_label_0 = ctx["append_think_label"];
  let chat_template_kwargs_0 = ctx["chat_template_kwargs"];
  let content_0 = ctx["content"];
  let reasoning_content_0 = ctx["reasoning_content"];
  let messages_0 = ctx["messages"];
  let tools_0 = ctx["tools"] ?? null;
  if (J.t(((v) => J.t(v) ? (J.attr(chat_template_kwargs_0, "options") !== undefined) : v)((chat_template_kwargs_0 !== undefined)))) {
    options_0 = J.attr(chat_template_kwargs_0, "options");
  }
  if (J.t(!J.t((options_0 !== undefined)))) {
    options_0 = ({"thinking_mode": true});
  }
  thinking_enabled_0 = (J.has(J.call(J.attr(options_0, "get"), "thinking_mode", true), ["open", "true", true]));
  image_count_0 = J.call(J.namespace, J.kw({"value": 0}));
  video_count_0 = J.call(J.namespace, J.kw({"value": 0}));
  render_content_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_4 = k.caller;
    let content_list_1 = p.length > 0 ? p[0] : "content_list" in k ? k["content_list"] : undefined;
    let accumulate_2 = p.length > 1 ? p[1] : "accumulate" in k ? k["accumulate"] : true;
    let role_3 = p.length > 2 ? p[2] : "role" in k ? k["role"] : "user";
    {
      let _items1 = J.iter(content_list_1);
      const _loop1 = J.loop(_items1);
      for (let _i1 = 0; _i1 < _items1.length; _i1++) {
        _loop1.index0 = _i1; const _it1 = _items1[_i1]; let content_item_5 = _it1;
        if (J.t((J.eq(J.attr(content_item_5, "type"), "text")))) {
          out.push(J.str(J.attr(content_item_5, "text")));
        } else if (J.t((J.has(J.attr(content_item_5, "type"), ["image_url", "image"])))) {
          if (J.t(accumulate_2)) {
            J.setattr(image_count_0, "value", J.add(J.attr(image_count_0, "value"), 1));
          }
          out.push(J.str(" "), "Picture", J.str((J.t(accumulate_2) ? J.concat(" ", J.attr(image_count_0, "value")) : "")), ":<|IMAGE_START|><|image@placeholder|><|IMAGE_END|>");
        } else if (J.t((J.has(J.attr(content_item_5, "type"), ["video_url", "video"])))) {
          if (J.t(accumulate_2)) {
            J.setattr(video_count_0, "value", J.add(J.attr(video_count_0, "value"), 1));
          }
          out.push(J.str(" "), "Video", J.str((J.t(accumulate_2) ? J.concat(" ", J.attr(video_count_0, "value")) : "")), ":<|VIDEO_START|><|video@placeholder|><|VIDEO_END|>");
          if (J.t(((v) => J.t(v) ? J.attr(J.attr(content_item_5, "video_url"), "subtitles") : v)(((v) => J.t(v) ? (J.attr(J.attr(content_item_5, "video_url"), "subtitles") !== undefined) : v)((J.attr(content_item_5, "video_url") !== undefined))))) {
            out.push(J.str(" "), "<Start of Video ASR>:");
            {
              let _items2 = J.iter(J.attr(J.attr(content_item_5, "video_url"), "subtitles"));
              const _loop2 = J.loop(_items2);
              for (let _i2 = 0; _i2 < _items2.length; _i2++) {
                _loop2.index0 = _i2; const _it2 = _items2[_i2]; let subtitle_6 = _it2;
                out.push("[", J.str(J.filter("format", "%.1f", J.item(subtitle_6, 1))), ",", J.str(J.filter("format", "%.1f", J.item(subtitle_6, 2))), "]", J.str(J.item(subtitle_6, 0)));
              }
            }
            out.push("<End of Video ASR>", J.str(" "));
          }
        }
      }
    }
    return out.join("");
  };
  build_messages_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_8 = k.caller;
    let messages_7 = p.length > 0 ? p[0] : "messages" in k ? k["messages"] : undefined;
    {
      let _items3 = J.iter(messages_7);
      const _loop3 = J.loop(_items3);
      for (let _i3 = 0; _i3 < _items3.length; _i3++) {
        _loop3.index0 = _i3; const _it3 = _items3[_i3]; let message_9 = _it3;
        let content_10 = content_0;
        let reasoning_content_11 = reasoning_content_0;
        if (J.t(J.test("string", J.attr(message_9, "content")))) {
          content_10 = J.attr(message_9, "content");
        } else if (J.t(J.test("iterable", J.attr(message_9, "content")))) {
          content_10 = J.call(render_content_0, J.attr(message_9, "content"), true, J.attr(message_9, "role"));
        } else {
          content_10 = "";
        }
        if (J.t((J.eq(J.attr(message_9, "role"), "user")))) {
          out.push(J.str(J.add("User: ", content_10)));
        } else if (J.t(((v) => J.t(v) ? !J.t(J.attr(_loop3, "first")) : v)((J.eq(J.attr(message_9, "role"), "system"))))) {
          out.push(J.str(J.add(content_10, "\n")));
        } else if (J.t((J.eq(J.attr(message_9, "role"), "assistant")))) {
          out.push(J.str("\nAssistant: "));
          reasoning_content_11 = "";
          if (J.t(((v) => J.t(v) ? J.test("string", J.attr(message_9, "reasoning_content")) : v)((J.attr(message_9, "reasoning_content") !== undefined)))) {
            reasoning_content_11 = J.attr(message_9, "reasoning_content");
          } else {
            if (J.t((J.has("</think>", content_10)))) {
              reasoning_content_11 = J.call(J.attr(J.item(J.call(J.attr(J.call(J.attr(J.item(J.call(J.attr(content_10, "split"), "</think>"), 0), "rstrip"), "\n"), "split"), "<think>"), J.neg(1)), "lstrip"), "\n");
              content_10 = J.call(J.attr(J.item(J.call(J.attr(content_10, "split"), "</think>"), J.neg(1)), "lstrip"), "\n");
            }
          }
          if (J.t(((v) => J.t(v) ? v : ((v) => J.t(v) ? reasoning_content_11 : v)(!J.t(J.attr(_loop3, "last"))))(J.attr(_loop3, "last")))) {
            out.push(J.str(J.add("\n", "<think>\n")), J.str((J.t(((v) => J.t(v) ? thinking_enabled_0 : v)((options_0 !== undefined))) ? J.call(J.attr(reasoning_content_11, "strip"), "\n") : "")), J.str("\n</think>\n\n"));
          }
          if (J.t((J.gt(J.filter("length", content_10), 0)))) {
            out.push(J.str(content_10));
          }
          if (J.t(J.attr(message_9, "tool_calls"))) {
            {
              let _items4 = J.iter(J.attr(message_9, "tool_calls"));
              const _loop4 = J.loop(_items4);
              for (let _i4 = 0; _i4 < _items4.length; _i4++) {
                _loop4.index0 = _i4; const _it4 = _items4[_i4]; let tool_call_12 = _it4;
                if (J.t(!J.t(J.attr(_loop4, "first")))) {
                  out.push(J.str("\n"));
                }
                if (J.t(J.attr(tool_call_12, "function"))) {
                  tool_call_12 = J.attr(tool_call_12, "function");
                }
                out.push(J.str("<tool_call>\n{\"name\": \""), J.str(J.attr(tool_call_12, "name")), J.str("\", \"arguments\": "));
                if (J.t(J.test("string", J.attr(tool_call_12, "arguments")))) {
                  out.push(J.str(J.attr(tool_call_12, "arguments")));
                } else {
                  out.push(J.str(J.filter("tojson", J.attr(tool_call_12, "arguments"))));
                }
                out.push(J.str("}\n</tool_call>\n"));
              }
            }
          }
          out.push(J.str("<|end_of_sentence|>"));
        } else if (J.t((J.eq(J.attr(message_9, "role"), "tool")))) {
          if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_7, J.sub(J.attr(_loop3, "index0"), 1)), "role"), "tool")))(J.attr(_loop3, "first")))) {
            out.push(J.str("User: "));
          }
          out.push(J.str("\n<tool_output>\n"), J.str(content_10), J.str("\n</tool_output>\n"));
        }
      }
    }
    return out.join("");
  };
  if (J.t(!J.t((add_generation_prompt_0 !== undefined)))) {
    add_generation_prompt_0 = true;
  }
  out.push(J.str("<|begin_of_sentence|>"));
  if (J.t((J.eq(J.attr(J.item(messages_0, 0), "role"), "system")))) {
    if (J.t(((v) => J.t(v) ? (J.eq(J.attr(J.item(messages_0, 0), "role"), "system")) : v)(messages_0))) {
      if (J.t(J.test("string", J.attr(J.item(messages_0, 0), "content")))) {
        out.push(J.str(J.attr(J.item(messages_0, 0), "content")));
      } else if (J.t(J.test("iterable", J.attr(J.item(messages_0, 0), "content")))) {
        sys_content_0 = J.call(render_content_0, J.attr(J.item(messages_0, 0), "content"));
        out.push(J.str(sys_content_0));
      }
    }
    out.push(J.str("\n"));
  } else {
    out.push(J.str("You are a multimodal AI assistant called ERNIE developed by Baidu based on the PaddlePaddle framework.\n"));
  }
  if (J.t(((v) => J.t(v) ? ((v) => J.t(v) ? v : (J.eq(J.attr(options_0, "parallel_tool_calls"), true)))((J.eq(J.attr(options_0, "parallel_tool_calls"), "true"))) : v)(((v) => J.t(v) ? (J.attr(options_0, "parallel_tool_calls") !== undefined) : v)((options_0 !== undefined))))) {
    out.push(J.str("\nparallel_tool_calls=True\n"));
  }
  if (J.t(tools_0)) {
    out.push(J.str("\n<tool_list>"), J.str("\n"), J.str("["));
    {
      let _items5 = J.iter(tools_0);
      const _loop5 = J.loop(_items5);
      for (let _i5 = 0; _i5 < _items5.length; _i5++) {
        _loop5.index0 = _i5; const _it5 = _items5[_i5]; let tool_13 = _it5;
        out.push(J.str("{\"type\": \"function\", \"function\": "), J.str(J.filter("tojson", J.attr(tool_13, "function"))), J.str("}"));
        if (J.t(!J.t(J.attr(_loop5, "last")))) {
          out.push(J.str(", "));
        }
      }
    }
    out.push(J.str("]"), J.str("\n</tool_list>"), J.str("\n"));
  }
  out.push(J.str(J.call(build_messages_0, messages_0)));
  if (J.t(add_generation_prompt_0)) {
    append_think_label_0 = false;
    if (J.t(!J.t(thinking_enabled_0))) {
      append_think_label_0 = true;
    }
    out.push(J.str("\nAssistant: \n<think>\n"));
    if (J.t(((v) => J.t(v) ? (J.attr(options_0, "tool_choice") !== undefined) : v)((options_0 !== undefined)))) {
      if (J.t((J.eq(J.attr(J.attr(options_0, "tool_choice"), "mode"), "required")))) {
        out.push(J.str("\u7cfb\u7edf\u8981\u6c42\u6211\u5fc5\u987b\u4f7f\u7528\u4e00\u4e2a\u6216\u591a\u4e2a\u5de5\u5177\uff0c\u6ce8\u610f\u8981\u8ba4\u771f\u586b\u5199\u53c2\u6570\uff0c\u82e5\u5fc5\u586b\u53c2\u6570\u5b58\u5728\u4fe1\u606f\u7f3a\u5931\uff0c\u9700\u505a\u51fa\u5408\u7406\u7684\u5047\u8bbe\uff0c\u4e0d\u53ef\u8be2\u95ee\u7528\u6237\u3002"));
        if (J.t(!J.t(thinking_enabled_0))) {
          out.push(J.str("\n</think>\n\n<tool_call>\n"));
          append_think_label_0 = false;
        } else {
          out.push(J.str("\u73b0\u5728\u5f00\u59cb\u5206\u6790\u7528\u6237\u9700\u6c42\uff0c"));
        }
      }
      if (J.t((J.eq(J.attr(J.attr(options_0, "tool_choice"), "mode"), "force")))) {
        out.push(J.str("\u7cfb\u7edf\u6307\u5b9a\u5fc5\u987b\u4f7f\u7528"), J.str(J.attr(J.attr(options_0, "tool_choice"), "name")), J.str("\u5de5\u5177\uff0c\u56e0\u6b64\u6211\u5c1d\u8bd5\u586b\u5199\u5408\u9002\u7684\u53c2\u6570\u6ee1\u8db3\u7528\u6237\u9700\u6c42\u3002\n</think>\n\n<tool_call>\n{\"name\": \""), J.str(J.attr(J.attr(options_0, "tool_choice"), "name")), J.str("\", \"arguments\":"));
        append_think_label_0 = false;
      }
    }
    out.push(J.str((J.t(append_think_label_0) ? "\n</think>\n\n" : "")));
  }
  return out.join("");
}
