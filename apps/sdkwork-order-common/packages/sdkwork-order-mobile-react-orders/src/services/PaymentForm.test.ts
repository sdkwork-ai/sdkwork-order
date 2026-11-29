import { describe, expect, it } from "vitest";

import { extractPaymentForm } from "./PaymentForm";

describe("provider cashier form", () => {
  it("extracts the signed action and hidden fields from Alipay WAP HTML", () => {
    const html = `<!DOCTYPE html><html><body>
      <form name="punchout_form" method="post"
        action="https://mclient.alipay.com/cashier/wapPay.htm?biz=1&amp;sign=abc">
        <input type="hidden" name="biz_content" value="{&quot;out_trade_no&quot;:&quot;t-1&quot;}"/>
        <input type='hidden' name='sign' value='sig-1'>
        <input type="submit" value="确认"/>
      </form>
    </body></html>`;
    const submission = extractPaymentForm(html);
    expect(submission).not.toBeNull();
    expect(submission?.method).toBe("post");
    expect(submission?.action).toBe(
      "https://mclient.alipay.com/cashier/wapPay.htm?biz=1&sign=abc",
    );
    expect(submission?.fields).toEqual([
      { name: "biz_content", value: '{"out_trade_no":"t-1"}' },
      { name: "sign", value: "sig-1" },
    ]);
  });

  it("does not turn a non-form response or an action-less form into a submission", () => {
    expect(extractPaymentForm('{"code":"10000"}')).toBeNull();
    expect(extractPaymentForm("<form><input name='a' value='b'></form>")).toBeNull();
  });
});
