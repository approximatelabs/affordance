// Converted from the chat template of naver-hyperclovax/HyperCLOVAX-SEED-Vision-Instruct-3B by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let messages_0 = ctx["messages"];
  let content_0 = ctx["content"];
  let role_0 = ctx["role"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  out.push("<|im_start|>tool_list\n<|im_end|>\n");
  {
    let _items1 = J.iter(messages_0);
    const _loop1 = J.loop(_items1);
    for (let _i1 = 0; _i1 < _items1.length; _i1++) {
      _loop1.index0 = _i1; const _it1 = _items1[_i1]; let message_1 = _it1;
      let content_2 = content_0;
      let role_3 = role_0;
      content_2 = J.item(message_1, "content");
      role_3 = J.item(message_1, "role");
      if (J.t(((v) => J.t(v) ? (!J.eq(role_3, "system")) : v)(J.attr(_loop1, "first")))) {
        out.push("<|im_start|>system\nYou are a helpful assistant.<|im_end|>\n");
      }
      if (J.t(J.test("string", J.item(message_1, "content")))) {
        out.push("<|im_start|>", J.str(role_3), "\n", J.str(J.item(message_1, "content")), "<|im_end|>\n");
      } else if (J.t(J.test("mapping", J.item(message_1, "content")))) {
        if (J.t((J.eq(J.item(content_2, "type"), "image")))) {
          out.push("<|im_start|>", J.str(role_3), " (mime)\n{\"type\": \"image/jpeg\", \"filename\": \"", J.str(J.item(content_2, "filename")), "\"}<|im_end|>\n<|im_start|>", J.str(role_3), " (vector)\n<|dummy3|><|im_end|>\n<|im_start|>image/aux\n\ub2e4\uc74c \uc911 ocr\uc740 \uc0ac\uc9c4\uc5d0\uc11c \uac80\ucd9c\ub41c \uae00\uc790\uc774\uace0, lens_keyword\ub294 \uc0ac\uc9c4\uc5d0\uc11c \ucd94\ucd9c\ub41c keyword\uc640 bbox \uc704\uce58\uc785\ub2c8\ub2e4. bbox\ub294 0~1 \uc0ac\uc774\ub85c \uc815\uaddc\ud654\ub41c [x1, y1, x2, y2]\uc758 \ud615\ud0dc\uc785\ub2c8\ub2e4. \ucc38\uace0\ud558\uc5ec \ub2f5\ubcc0\ud558\uc138\uc694. {\"ocr\": \"", J.str(((v) => J.t(v) ? v : "")(J.item(content_2, "ocr"))), "\", \"lens_keywords\": \"", J.str(((v) => J.t(v) ? v : "")(J.item(content_2, "lens_keywords"))), "\", \"lens_local_keywords\": \"", J.str(((v) => J.t(v) ? v : "")(J.item(content_2, "lens_local_keywords"))), "\"}<|im_end|>\n");
        } else if (J.t((J.eq(J.item(content_2, "type"), "video")))) {
          out.push("<|im_start|>", J.str(role_3), " (mime)\n{\"type\": \"video/mp4\", \"filename\": \"", J.str(J.item(content_2, "filename")), "\"}<|im_end|>\n<|im_start|>", J.str(role_3), " (vector)\n<|_unuse_missing_100270|><|im_end|>\n<|im_start|>image/aux\n");
          if (J.t(J.call(J.attr(content_2, "get"), "is_final_grid"))) {
            out.push("\ub2e4\uc74c \uc911 lens_keyword\ub294 \uc0ac\uc9c4\uc5d0\uc11c \ucd94\ucd9c\ub41c keyword\uc640 bbox \uc704\uce58\uc785\ub2c8\ub2e4. bbox\ub294 0~1 \uc0ac\uc774\ub85c \uc815\uaddc\ud654\ub41c [x1, y1, x2, y2]\uc758 \ud615\ud0dc\uc785\ub2c8\ub2e4. video_time_stamp\ub294 \ube44\ub514\uc624\uc5d0\uc11c \ud574\ub2f9 \uad6c\uac04\uc758 \uc2dc\uac04 \uc815\ubcf4\uc785\ub2c8\ub2e4. speech_to_text\ub294 \ube44\ub514\uc624 \uc18d\uc5d0\uc11c\uc758 \ub300\ud654, \uc74c\uc131, \uc18c\ub9ac, \ub300\uc0ac, \uadf8\ub9ac\uace0 \ub9d0\uc744 \uc804\ubd80 \uae00\ub85c \ubc1b\uc544 \uc801\uc740 \uac83 \uc785\ub2c8\ub2e4. \ucc38\uace0\ud558\uc5ec \ub2f5\ubcc0\ud558\uc138\uc694. {\"video_time_stamp\": \"", J.str(J.item(content_2, "video_time_stamp")), "\", \"lens_keywords\": \"", J.str(J.call(J.attr(content_2, "get"), "lens_keywords", "")), "\", \"lens_local_keywords\": \"", J.str(J.call(J.attr(content_2, "get"), "lens_local_keywords", "")), "\", \"speech_to_text\": \"", J.str(J.call(J.attr(content_2, "get"), "speech_to_text", "")), "\"}\n");
          } else {
            out.push("\ub2e4\uc74c \uc911 video_time_stamp\ub294 \ube44\ub514\uc624\uc5d0\uc11c \ud574\ub2f9 \uad6c\uac04\uc758 \uc2dc\uac04 \uc815\ubcf4\uc785\ub2c8\ub2e4. \ucc38\uace0\ud558\uc5ec \ub2f5\ubcc0\ud558\uc138\uc694. {\"video_time_stamp\": \"", J.str(J.item(content_2, "video_time_stamp")), "\"}\n");
          }
          out.push("<|im_end|>\n");
        } else if (J.t((J.eq(J.item(content_2, "type"), "text")))) {
          out.push("<|im_start|>", J.str(role_3), "\n", J.str(J.item(content_2, "text")), "<|im_end|>\n");
        }
      } else if (J.t(J.test("sequence", J.item(message_1, "content")))) {
        {
          let _items2 = J.iter(J.item(message_1, "content"));
          const _loop2 = J.loop(_items2);
          for (let _i2 = 0; _i2 < _items2.length; _i2++) {
            _loop2.index0 = _i2; const _it2 = _items2[_i2]; let content_4 = _it2;
            if (J.t((J.eq(J.item(content_4, "type"), "image")))) {
              out.push("<|im_start|>", J.str(role_3), " (mime)\n{\"type\": \"image/jpeg\", \"filename\": \"", J.str(J.item(content_4, "filename")), "\"}<|im_end|>\n<|im_start|>", J.str(role_3), " (vector)\n<|dummy3|><|im_end|>\n<|im_start|>image/aux\n\ub2e4\uc74c \uc911 ocr\uc740 \uc0ac\uc9c4\uc5d0\uc11c \uac80\ucd9c\ub41c \uae00\uc790\uc774\uace0, lens_keyword\ub294 \uc0ac\uc9c4\uc5d0\uc11c \ucd94\ucd9c\ub41c keyword\uc640 bbox \uc704\uce58\uc785\ub2c8\ub2e4. bbox\ub294 0~1 \uc0ac\uc774\ub85c \uc815\uaddc\ud654\ub41c [x1, y1, x2, y2]\uc758 \ud615\ud0dc\uc785\ub2c8\ub2e4. \ucc38\uace0\ud558\uc5ec \ub2f5\ubcc0\ud558\uc138\uc694. {\"ocr\": \"", J.str(((v) => J.t(v) ? v : "")(J.item(content_4, "ocr"))), "\", \"lens_keywords\": \"", J.str(((v) => J.t(v) ? v : "")(J.item(content_4, "lens_keywords"))), "\", \"lens_local_keywords\": \"", J.str(((v) => J.t(v) ? v : "")(J.item(content_4, "lens_local_keywords"))), "\"}<|im_end|>\n");
            } else if (J.t((J.eq(J.item(content_4, "type"), "video")))) {
              out.push("<|im_start|>", J.str(role_3), " (mime)\n{\"type\": \"video/mp4\", \"filename\": \"", J.str(J.item(content_4, "filename")), "\"}<|im_end|>\n<|im_start|>", J.str(role_3), " (vector)\n<|_unuse_missing_100270|><|im_end|>\n<|im_start|>image/aux\n");
              if (J.t(J.call(J.attr(content_4, "get"), "is_final_grid"))) {
                out.push("\ub2e4\uc74c \uc911 lens_keyword\ub294 \uc0ac\uc9c4\uc5d0\uc11c \ucd94\ucd9c\ub41c keyword\uc640 bbox \uc704\uce58\uc785\ub2c8\ub2e4. bbox\ub294 0~1 \uc0ac\uc774\ub85c \uc815\uaddc\ud654\ub41c [x1, y1, x2, y2]\uc758 \ud615\ud0dc\uc785\ub2c8\ub2e4. video_time_stamp\ub294 \ube44\ub514\uc624\uc5d0\uc11c \ud574\ub2f9 \uad6c\uac04\uc758 \uc2dc\uac04 \uc815\ubcf4\uc785\ub2c8\ub2e4. speech_to_text\ub294 \ube44\ub514\uc624 \uc18d\uc5d0\uc11c\uc758 \ub300\ud654, \uc74c\uc131, \uc18c\ub9ac, \ub300\uc0ac, \uadf8\ub9ac\uace0 \ub9d0\uc744 \uc804\ubd80 \uae00\ub85c \ubc1b\uc544 \uc801\uc740 \uac83 \uc785\ub2c8\ub2e4. \ucc38\uace0\ud558\uc5ec \ub2f5\ubcc0\ud558\uc138\uc694. {\"video_time_stamp\": \"", J.str(J.item(content_4, "video_time_stamp")), "\", \"lens_keywords\": \"", J.str(J.call(J.attr(content_4, "get"), "lens_keywords", "")), "\", \"lens_local_keywords\": \"", J.str(J.call(J.attr(content_4, "get"), "lens_local_keywords", "")), "\", \"speech_to_text\": \"", J.str(J.call(J.attr(content_4, "get"), "speech_to_text", "")), "\"}\n");
              } else {
                out.push("\ub2e4\uc74c \uc911 video_time_stamp\ub294 \ube44\ub514\uc624\uc5d0\uc11c \ud574\ub2f9 \uad6c\uac04\uc758 \uc2dc\uac04 \uc815\ubcf4\uc785\ub2c8\ub2e4. \ucc38\uace0\ud558\uc5ec \ub2f5\ubcc0\ud558\uc138\uc694. {\"video_time_stamp\": \"", J.str(J.item(content_4, "video_time_stamp")), "\"}\n");
              }
              out.push("<|im_end|>\n");
            } else if (J.t((J.eq(J.item(content_4, "type"), "text")))) {
              out.push("<|im_start|>", J.str(role_3), "\n", J.str(J.item(content_4, "text")), "<|im_end|>\n");
            }
          }
        }
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push("<|im_start|>assistant\n");
  }
  return out.join("");
}
