/**
 * Runs inside the page, so it can't use anything defined outside itself.
 * Returns whether it filled anything in.
 */
export function fillLogin(username, password) {
  const inputs = [];
  const collect = (root) => {
    for (const element of root.querySelectorAll("*")) {
      if (element instanceof HTMLInputElement) inputs.push(element);
      const shadow = chrome.dom.openOrClosedShadowRoot(element);
      if (shadow) collect(shadow);
    }
  };
  collect(document);

  const usable = inputs.filter(
    (input) =>
      !input.disabled &&
      !input.readOnly &&
      input.checkVisibility({ opacityProperty: true, visibilityProperty: true }),
  );
  const hint = (input) => input.autocomplete.toLowerCase();
  const passwords = usable.filter((input) => input.type === "password");
  const passwordInput =
    passwords.find((input) => hint(input).includes("current-password")) ??
    passwords.find((input) => !hint(input).includes("new-password"));

  const texts = usable.filter((input) => ["text", "email", "tel"].includes(input.type));
  let usernameInput;
  if (passwordInput) {
    // The closest field before the password, in the same form.
    const at = usable.indexOf(passwordInput);
    usernameInput = texts.findLast(
      (input) => usable.indexOf(input) < at && input.form === passwordInput.form,
    );
  } else if (passwords.length === 0) {
    // Some sites ask for the username on a page of its own.
    usernameInput =
      texts.find((input) => /username|email/.test(hint(input))) ??
      texts.find((input) => input.type === "email") ??
      texts.find((input) => /user|e-?mail|login/i.test(`${input.name} ${input.id}`));
  }

  const put = (input, value) => {
    if (!input || !value) return false;
    input.focus();
    input.value = value;
    input.dispatchEvent(new InputEvent("input", { bubbles: true, composed: true }));
    input.dispatchEvent(new Event("change", { bubbles: true }));
    return true;
  };
  const filledUsername = put(usernameInput, username);
  const filledPassword = put(passwordInput, password);
  return filledUsername || filledPassword;
}
