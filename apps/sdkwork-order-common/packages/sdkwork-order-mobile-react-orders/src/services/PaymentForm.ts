/**
 * Alipay cashier form submission.
 *
 * `alipay.trade.wap.pay` / `alipay.trade.page.pay` answer with an HTML form
 * whose hidden inputs carry the signed request. Navigating to the form's
 * `action` URL with a GET sends none of those fields, so the gateway rejects
 * the payment. The backend already surfaces the form as `paymentParams.payForm`;
 * the cashier must submit it instead of treating the action URL as a link.
 */

/** One hidden input of a provider cashier form. */
export interface PaymentFormField {
  readonly name: string;
  readonly value: string;
}

/** Parsed provider cashier form. */
export interface PaymentFormSubmission {
  readonly action: string;
  readonly method: "get" | "post";
  readonly fields: readonly PaymentFormField[];
}

const FORM_TAG_PATTERN = /<form\b([^>]*)>([\s\S]*?)<\/form>/iu;
const INPUT_TAG_PATTERN = /<input\b([^>]*?)\/?>/giu;
const ATTRIBUTE_PATTERN = /([A-Za-z_:][-A-Za-z0-9_:.]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))/gu;

function decodeHtmlEntities(value: string): string {
  return value
    .replace(/&quot;/giu, '"')
    .replace(/&#0*39;|&apos;/giu, "'")
    .replace(/&lt;/giu, '<')
    .replace(/&gt;/giu, '>')
    .replace(/&#0*38;|&amp;/giu, '&');
}

function readAttributes(source: string): Record<string, string> {
  const attributes: Record<string, string> = {};
  for (const match of source.matchAll(ATTRIBUTE_PATTERN)) {
    const name = match[1]?.trim().toLowerCase();
    if (!name) {
      continue;
    }
    attributes[name] = decodeHtmlEntities(match[2] ?? match[3] ?? match[4] ?? '');
  }
  return attributes;
}

/**
 * Extracts a submittable provider cashier form from response HTML.
 *
 * Returns `null` for a response that is not a form (an error page, a plain
 * URL). Inputs without a name or with `type=submit` are not request fields and
 * are skipped.
 */
export function extractPaymentForm(html: string): PaymentFormSubmission | null {
  const formMatch = FORM_TAG_PATTERN.exec(html);
  if (!formMatch) {
    return null;
  }
  const attributes = readAttributes(formMatch[1] ?? '');
  const action = (attributes.action ?? '').trim();
  if (!action) {
    return null;
  }
  const method = (attributes.method ?? 'post').trim().toLowerCase() === 'get' ? 'get' : 'post';
  const fields: PaymentFormField[] = [];
  for (const match of (formMatch[2] ?? '').matchAll(INPUT_TAG_PATTERN)) {
    const input = readAttributes(match[1] ?? '');
    const name = (input.name ?? '').trim();
    if (!name) {
      continue;
    }
    if ((input.type ?? '').trim().toLowerCase() === 'submit') {
      continue;
    }
    fields.push({ name, value: input.value ?? '' });
  }
  return { action, method, fields };
}

/**
 * Submits a provider cashier form in the current page.
 *
 * The provider's own form is never injected as raw HTML: only the parsed action
 * and named inputs are re-created, so a response cannot smuggle a script into
 * the cashier. Returns `false` when the HTML is not a submittable form or the
 * DOM is unavailable (SSR/tests), letting the caller surface a retry.
 */
export function submitPaymentForm(html: string): boolean {
  if (typeof document === 'undefined') {
    return false;
  }
  const submission = extractPaymentForm(html);
  if (!submission) {
    return false;
  }
  const form = document.createElement('form');
  form.method = submission.method;
  form.action = submission.action;
  form.style.display = 'none';
  for (const field of submission.fields) {
    const input = document.createElement('input');
    input.type = 'hidden';
    input.name = field.name;
    input.value = field.value;
    form.appendChild(input);
  }
  document.body.appendChild(form);
  try {
    // Call the prototype method: an input named `submit` shadows `form.submit`.
    HTMLFormElement.prototype.submit.call(form);
  } finally {
    form.remove();
  }
  return true;
}
