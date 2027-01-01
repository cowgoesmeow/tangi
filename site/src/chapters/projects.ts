export interface Exercise {
  task: string;
  checkpoint: string;
  hint: string;
}

export const projects: Record<string, Exercise[]> = {
  boundaries: [
    {
      task: 'Predict copies("2"), copies("0") and copies("2 boxes"), then run each input.',
      checkpoint:
        "Two copies succeed, zero fails the domain rule, and a partial number fails parsing before the rule runs.",
      hint: "A strict parser must not quietly accept the numeric prefix of a longer input.",
    },
    {
      task: "Run valid and broken JSON through the same consumer, then make the async adapter throw before returning its promise.",
      checkpoint:
        "Captured operations return Err for both a synchronous throw and asynchronous rejection; successful JSON remains unknown until validated.",
      hint: "Put the operation inside Result.try's callback. Creating the promise before capture leaves an earlier throw outside it.",
    },
    {
      task: "Choose which failures a settings screen should show as data and which should leave the operation exceptionally.",
      checkpoint:
        "You can explain why a small capture preserves useful error context and why cleanup belongs in finally.",
      hint: "Do not disguise every programming error as invalid JSON. Await and propagation do not by themselves catch rejection.",
    },
  ],
  readings: [
    {
      task: "Write down the accepted sensor range and decide what an empty batch should do before implementing it.",
      checkpoint:
        "The project is installed and you can explain why a broken reading must reject the whole batch.",
      hint: "Both endpoints, -50 and 60, are valid. A blank argument is not zero.",
    },
    {
      task: 'Trace ["18", "broken", "26"] through parseReading and mapResult without running it.',
      checkpoint:
        "You can identify the first Err and explain why neither the average nor the warm count is calculated.",
      hint: "The ? operator returns the error before the aggregation code is reached.",
    },
    {
      task: "Run the four supplied CLI commands, then switch the consumer to the handwritten TypeScript version.",
      checkpoint:
        "Both implementations print the exact four reports shown, including all three error messages.",
      hint: "Rebuild the Tangi module before running it. Only the import changes for the TypeScript alternative.",
    },
    {
      task: "Try -50 and 60 together, a blank argument, and two invalid arguments in one batch.",
      checkpoint:
        "The boundary batch reports mean 5.0 C and one warm reading; blank input fails and only the first invalid argument is reported.",
      hint: "Do not drop invalid readings or convert a blank argument to a valid zero.",
    },
  ],
  checkout: [
    {
      task: "List which data belongs to Cart, Paying and Paid before creating the module.",
      checkpoint:
        "The project is ready and you can explain why a receipt is owned by Paid rather than an optional field on every state.",
      hint: "Use enum Checkout { Cart, Paying(number), Paid(number, string), } for states and struct Transition { state: Checkout, message: string } for the result. This models the domain, not verification of a provider response.",
    },
    {
      task: "Trace Confirm from Cart, Submit(42) from Cart, and Cancel from Paying.",
      checkpoint:
        "Early confirmation preserves Cart; submission enters Paying; cancellation returns to Cart.",
      hint: "Every state/action pair needs a decision. Rejected actions return the original state.",
    },
    {
      task: "Run the supplied dispatch sequence and compare every line, not just the final state.",
      checkpoint:
        "All nine output lines agree, including duplicate submit and cancellation after payment.",
      hint: "dispatch must store result.state before describing it.",
    },
    {
      task: "Add Refunded(number), rebuild, and use the diagnostics to locate every missing state handler.",
      checkpoint:
        "You have made an explicit transition policy and display label for Refunded without hiding missing cases behind a wildcard.",
      hint: "Both transition and describe must cover the new state. Revert the experiment if you want to retain the original model.",
    },
  ],
  backend: [
    {
      task: 'Predict respond("POST", "/missing") before running the handler.',
      checkpoint:
        "You expect status 405 because method validation precedes route selection; GET /missing returns 404.",
      hint: "The domain returns response data. The HTTP adapter constructs the actual Response.",
    },
    {
      task: "Run the three consumer cases and temporarily change an expected body to prove that a mismatch is detected.",
      checkpoint:
        "The original cases print 200 ok, 404 Not found and 405 Method not allowed; an incorrect expectation fails.",
      hint: "Restore the correct expectation afterward. Checking status alone would miss a wrong response body.",
    },
    {
      task: "Start the server and run all three curl commands in a second terminal.",
      checkpoint:
        "HTTP statuses match the pure consumer, and responses have a text/plain UTF-8 content type.",
      hint: "Use request URL.pathname; the domain module should not depend on Bun request objects.",
    },
    {
      task: "Identify the exact files and runtime needed to deploy, then describe how you would restore the previous release.",
      checkpoint:
        "Your artifact includes package mappings, dist, the server, dependencies and lockfile; rollback restores the complete prior artifact.",
      hint: "Copying dist alone loses #tangi/backend resolution. Do not rebuild old source with a different compiler and call that the same artifact.",
    },
  ],
  migration: [
    {
      task: "Compare the three label conversions for null and an empty string, before changing any caller.",
      checkpoint:
        "You distinguish preserved null, null collapsed to undefined, and absence converted back to null.",
      hint: "An empty string is a present value. Conversion cannot recover a distinction already discarded.",
    },
    {
      task: "Create the strict consumer configuration and inspect the shared pricing cases.",
      checkpoint:
        "Both implementations remain reachable, and positive, zero and negative quantities have explicit expected results.",
      hint: "Generate Tangi declarations before checking the TypeScript consumer. Keep strict optional-property checks enabled.",
    },
    {
      task: "Explain why {} and { required: undefined } satisfy different contracts, then inspect the adapter assertions.",
      checkpoint:
        "clearRequired() is true and sendOptional() is false; you can explain the Object.hasOwn difference without a cast.",
      hint: "Do not use truthiness to determine property presence, and keep tuple positions as tuple positions.",
    },
    {
      task: "Run checks in the documented order, then switch only the selected application boundary import.",
      checkpoint:
        "The consumer prints “Both implementations agree; boundary presence preserved” before you switch, and the same consumer cases still pass afterward.",
      hint: "An API-compatible declaration is not evidence that behavior agrees. Keep both success and failure cases.",
    },
    {
      task: "Rehearse the source-level rollback and separately identify your deployed-artifact rollback.",
      checkpoint:
        "You can restore ./pricing for a source rollback and retain the prior complete artifact for an immediate deployment rollback.",
      hint: "Keep the original TypeScript implementation through the rollback window; do not silently change the compiler pin.",
    },
  ],
  cookbook: [
    {
      task: "Trace a missing file through the local TypeScript adapter, and distinguish that boundary from the untrusted nanoid import.",
      checkpoint:
        "The rejected read becomes Unavailable inside the adapter; nanoid is handled with Ok/Err rather than marked trusted.",
      hint: "await must remain inside try to catch rejection. Run the provided consumer to check both the real dependency and filesystem behavior.",
    },
    {
      task: "Choose a new route or checkout state and identify which exhaustive handlers would need to change.",
      checkpoint:
        "You can distinguish compile-time coverage of domain variants from runtime validation of incoming data.",
      hint: "A never check or exhaustive match does not validate arbitrary JSON.",
    },
    {
      task: 'Predict displayName for undefined, null and "", then contrast a display value with a PATCH operation.',
      checkpoint:
        "The values are not loaded, anonymous and the empty string; Clear and Unchanged remain distinct patch operations.",
      hint: "A nullish fallback would collapse states that this display contract deliberately preserves.",
    },
    {
      task: "Run the analyze and dry-run commands on your own candidate before creating siblings; identify the explicit candidate entry for API checking.",
      checkpoint:
        "The candidate, not the unchanged TypeScript entry, is compared to the API snapshot and exercised by the same consumers.",
      hint: "Keep originals, review every diagnostic, and never emit both siblings to the same JavaScript destination.",
    },
    {
      task: "Describe a runtime failure investigation and list the complete recovery set before attempting an upgrade.",
      checkpoint:
        "You start with a small consumer, never edit generated output, and retain the compiler pin, source, lockfile, mappings and deployed artifact together.",
      hint: "Editor recovery is version-specific. Follow the source tutorial’s linked recovery instructions rather than assuming a new editor works with an old compiler.",
    },
  ],
};
