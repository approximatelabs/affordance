// Converted from the chat template of nvidia/Flora-Captioner by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let render_content_0 = ctx["render_content"];
  let messages_0 = ctx["messages"];
  let tools_0 = ctx["tools"] ?? null;
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  render_content_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_3 = k.caller;
    let content_1 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    let is_system_content_2 = p.length > 1 ? p[1] : "is_system_content" in k ? k["is_system_content"] : false;
    if (J.t(J.test("string", content_1))) {
      out.push(J.str(content_1));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_1)) : v)(J.test("iterable", content_1)))) {
      {
        let _items1 = J.iter(content_1);
        const _loop1 = J.loop(_items1);
        for (let _i1 = 0; _i1 < _items1.length; _i1++) {
          _loop1.index0 = _i1; const _it1 = _items1[_i1]; let item_4 = _it1;
          if (J.t(((v) => J.t(v) ? v : (J.eq(J.attr(item_4, "type"), "image")))(((v) => J.t(v) ? v : (J.has("image_url", item_4)))((J.has("image", item_4)))))) {
            if (J.t(is_system_content_2)) {
              out.push(J.str(J.call(J.raise_exception, "System message cannot contain images.")));
            }
            out.push(J.str("<|vision_start|><|image_pad|><|vision_end|>"));
          } else if (J.t(((v) => J.t(v) ? v : (J.eq(J.attr(item_4, "type"), "video")))((J.has("video", item_4))))) {
            if (J.t(is_system_content_2)) {
              out.push(J.str(J.call(J.raise_exception, "System message cannot contain videos.")));
            }
            out.push(J.str("<|vision_start|><|video_pad|><|vision_end|>"));
          } else if (J.t((J.has("text", item_4)))) {
            out.push(J.str(J.attr(item_4, "text")));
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
  if (J.t(tools_0)) {
    out.push(J.str(J.call(J.raise_exception, "This chat template does not support tools.")));
  }
  {
    let _items2 = J.iter(messages_0);
    const _loop2 = J.loop(_items2);
    for (let _i2 = 0; _i2 < _items2.length; _i2++) {
      _loop2.index0 = _i2; const _it2 = _items2[_i2]; let message_5 = _it2;
      if (J.t((J.eq(J.attr(message_5, "role"), "system")))) {
        if (J.t(!J.t(J.attr(_loop2, "first")))) {
          out.push(J.str(J.call(J.raise_exception, "System message must be first.")));
        }
        out.push(J.str(J.add(J.add("<|im_start|>system\n", J.call(render_content_0, J.attr(message_5, "content"), true)), "<|im_end|>\n")));
      } else if (J.t(((v) => J.t(v) ? v : (J.eq(J.attr(message_5, "role"), "assistant")))((J.eq(J.attr(message_5, "role"), "user"))))) {
        out.push(J.str(J.add(J.add(J.add(J.add("<|im_start|>", J.attr(message_5, "role")), "\n"), J.call(render_content_0, J.attr(message_5, "content"))), "<|im_end|>\n")));
      } else {
        out.push(J.str(J.call(J.raise_exception, "Only system/user/assistant roles are supported.")));
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|im_start|>assistant\n"));
  }
  return out.join("");
}
