# Tangi documentation drafts

Proposed APIs, not a reference for the shipped compiler. Keep the editable examples and diagram here until the features in [the roadmap](PROPOSALS.md) are ready. Before publication, run each example against the release candidate with concrete fixtures. The survey service below is illustrative.

## When the database writes more slowly than you can analyze responses

Imagine a survey with 100,000 responses. Fetching all the rows before starting analysis wastes memory. Running ten requests at once helps throughput, but it doesn't stop finished results piling up behind a slow database writer.

Start with a cursor and give each stage a limit:

```tangi
database.streamResponses(surveyId)
    |> Stream.map(analyze, concurrency: 4)
    |> Stream.buffer(8)
    |> Stream.chunk(10)
    |> Stream.forEach(saveBatch)
    |> await
```

```mermaid
flowchart LR
    A[Database cursor] --> B[Concurrent map]
    B --> C[Buffer]
    C --> D[Chunk]
    D --> E[Database writes]

    B --- F[4 outstanding]
    C --- G[8 buffered]
    D --- H[10 per batch]

    E -. Slow consumer .-> D
    D -. Backpressure .-> C
    C -. Full buffer .-> B
    B -. Pause reads .-> A
```

Read the solid arrows forward to follow a response. Read the dotted arrows backward to see what happens when a write stalls. Once the buffer fills and the map has four outstanding items, the pipeline stops requesting rows. When the writer finishes, requests resume. This is backpressure.

Try removing `Stream.buffer(8)`. You still get four concurrent analyses, but no extra eight-result cushion while the writer is busy. These are element limits, not byte limits; the database driver may have its own read-ahead. For 23 rows, verify that the final three reach the writer after two full batches.

## Stop after finding enough examples

A report preview only shows the first 20 negative comments. Don't flatten every survey answer just to discard almost all of them.

```tangi
const comments = responses
    |> Stream.filter(response => response.completed)
    |> Stream.flatMap(response => response.answers)
    |> Stream.filter(answer => answer.score < 3)
    |> Stream.map(answer => answer.comment)
    |> Stream.take(20)
    |> Stream.collect
```

An array can enter the pipeline directly. Unlike successive eager array operations, these stages process one answer through the chain before requesting another. Once the preview is full, the rest of the input is unnecessary.

## Mix local checks and remote requests

```tangi
const names = users
    |> Stream.filter(user => user.active)
    |> Stream.map(user => fetchProfile(user.id))
    |> Stream.filter(profile => profile.verified)
    |> Stream.map(profile => profile.displayName)
    |> Stream.collect
    |> await
```

Inactive users never trigger a request. The first async callback makes the remaining pipeline asynchronous, but doesn't start overlapping requests. Put `await` at the terminal. Add `concurrency: 5` to the profile lookup only when overlapping those requests is safe.

## Avoid opening a cursor until the preview is requested

```tangi
const responses = Stream.defer(lazy database.streamResponses(surveyId))

const firstNegative = responses
    |> Stream.find(response => response.score < 3)
    |> await
```

`Stream.from(database.streamResponses(surveyId))` calls the factory immediately. `defer` delays that call until consumption and calls it again on a second pass. `find` closes the cursor on an early match. Collect explicitly if two views need the same snapshot rather than two queries.

## Share an AI budget without letting a backfill monopolize it

Create one pool for the application, not one per request. Pass it to interactive and background operations. Its owner closes it at application shutdown.

```tangi
const ai = Pool.create(20)

async fn analyzeSurvey(surveyId: SurveyId, signal: AbortSignal) {
    database.streamResponses(surveyId)
        |> Stream.filter(response => response.completed)
        |> Stream.map(
            (response, workerSignal) => analyzeResponse(response, workerSignal),
            pool: ai,
            concurrency: 5,
            order: Completion,
        )
        |> Stream.buffer(20)
        |> Stream.chunk(100)
        |> Stream.forEach(
            (batch, workerSignal) => database.saveAnalyses(batch, workerSignal),
            concurrency: 2,
            signal: signal,
        )
        |> await
}
```

Each backfill uses at most five of the twenty shared slots. This is a cap per invocation, not a reservation for interactive traffic. Here each analysis carries its response ID and the writes are independent, so a slow first request needn't hold up later results. The writer may have two batches in flight. If the caller cancels, workers receive cancellation and the stream stops pulling; completed writes are not rolled back.

## Choose order by what the consumer needs

```tangi
const pages = pageIds
    |> Stream.map(fetchPage, concurrency: 4)
    |> Stream.collect
    |> await
```

Use the default input order when assembling a report. If page two finishes before page one, it waits. A downstream buffer cannot unblock it. For independent previews, `order: Completion` lets the UI show page two immediately. Neither mode orders side effects inside workers; keep writes sequential when one depends on the previous write.

## Decide when an expensive dependency is created

```tangi
const send = sendRequest(createClient(), _)
const sendFresh = request => sendRequest(createClient(), request)
```

The partial captures one client now. The lambda creates one per request. When the API accepts a client factory instead of a client, you can postpone initialization and choose whether to share it:

```tangi
const getClient = lazy createClient() |> Memo.once
const sendOnDemand = sendWithFactory(getClient, _)
```

Without `Memo.once`, calling the factory twice creates two clients. `lazy` alone never caches a result. Share this client only if its lifetime belongs to the application. If each caller disposes its own client with `using`, give each caller a fresh one.

## Reuse a compiled survey without caching live answers

```tangi
const compile = Memo.create(compileSurveyDefinition, capacity: 128)
const loadResponses = Memo.singleflight(fetchResponses)
```

Use the immutable survey definition text as the compilation key when it fully determines the output. The cache keeps up to 128 entries, evicting the least recently used. A returned syntax error is reusable too: the same invalid text still has the same error.

For live responses, create `loadResponses` inside the authorized request scope. Two dashboard panels requesting the same survey while its read is pending share the work. Once it settles, the next call reads fresh data, even if the previous call returned `Err`. Never share a read keyed only by survey ID across callers with different permissions.

## Read a survey again after saving

```tangi
const load = Memo.create(fetchSurvey, capacity: 128)
const before = load(id).await?
saveSurvey(id, changes).await?
load.invalidate(id)
const after = load(id).await?
```

Keep `load` within one authorization scope. Invalidate after a successful write so the next call starts another read. An older pending read still resolves for its existing callers, but cannot restore the removed entry or evict the replacement. If `fetchSurvey` itself uses singleflight, the new read can still join the older one. Use the underlying unshared reader when that would be incorrect.

## Import valid rows without losing the rejection report

For a migration, one invalid email shouldn't prevent the other users from importing. Avoid querying the directory for a row that already failed decoding. Keep the row number in the error so the person correcting the CSV can find it.

```tangi
fn prepareUser(row: CsvRow): Result<User, ImportError> {
    UserCsv.decode(row)
        |> Result.mapErr(error => invalidRow(row.number, error))
}

csv.streamRows(file)
    |> Stream.map(prepareUser)
    |> Stream.mapOk(normalizeUser)
    |> Stream.andThen(checkAvailability, pool: directory, concurrency: 5)
    |> Stream.skipErrors(writeRejectedRow)
    |> Stream.chunk(500)
    |> Stream.forEach(saveBatch)
    |> await
```

`normalizeUser` returns a user. `checkAvailability` returns an async `Result<User, ImportError>`. Neither runs on an earlier failure. `writeRejectedRow` must complete before that failure is discarded; if writing the report rejects, stop the import. Already committed batches remain committed.

For a validation-only preview, replace `skipErrors` and the writing stages with `Stream.collectResults(errors: UpTo(100))` and await the result. This reports at most 100 errors without writing users. To stop at the first emitted failure instead, use `Stream.tryCollect`.

## Explain a failed survey publication without exposing the database

A survey owner can fix a low response count. They cannot act on a database driver's error message. Give the UI a stable code and keep the original cause available for diagnostics.

```tangi
#[derive(Error)]
enum SurveyError {
    #[error(
        `Expected at least ${minimum} responses, received ${actual}`,
        code: "INSUFFICIENT_RESPONSES",
    )]
    InsufficientResponses { minimum: number, actual: number },

    #[error("Could not save the survey", code: "SURVEY_SAVE_FAILED")]
    #[from]
    Storage(DatabaseError),

    #[error(`Could not send invitations for survey ${surveyId}`, code: "INVITATION_FAILED")]
    InvitationFailed {
        surveyId: SurveyId,
        #[cause]
        cause: NotificationError,
    },
}

const error = SurveyError.InsufficientResponses { minimum: 10, actual: 3 }
const message = error.message()
const code = error.code()
```

The message reads “Expected at least 10 responses, received 3”. The UI can use `INSUFFICIENT_RESPONSES` even after the wording changes. `error.cause()` is `None` here. A storage failure propagated with `?` retains the database error instead. For invitations, use `Result.mapErr` to attach the survey ID because the notification error alone cannot supply it.

At a reporting boundary that requires a native exception, call `Error.toNative(error)`. The new stack starts there. Keep any original native cause for troubleshooting, and select public response fields explicitly rather than returning internal diagnostics to the browser.

## Tell a bad email address from an unavailable service

A bulk invitation screen should highlight an invalid address on the right row. A failed directory lookup needs a retry, not a red border on the email field.

```tangi
#[derive(Error, ValidationIssue)]
enum EmailError {
    #[error("Email is required", code: "EMAIL_EMPTY")]
    Empty,

    #[error("Invalid email format", code: "EMAIL_INVALID")]
    InvalidFormat,
}

fn validateEmail(value: string): Result<(), EmailError> {
    if value == "" {
        return Err(EmailError.Empty)
    }
    if !isValidEmail(value) {
        return Err(EmailError.InvalidFormat)
    }
    Ok(())
}

#[validate(validateEmail)]
brand Email = string

struct Invitation {
    email: Email
}

struct InviteBatch {
    invitations: Array<Invitation>
}

const direct = Email("")
const batch = Codec.derive<InviteBatch>().decode({
    invitations: [{ email: "" }, { email: "not-an-address" }],
}, errors: All)
```

`isValidEmail` is the application's format check. Direct construction retains `EmailError.Empty` for pattern matching. Decoding instead reports `EMAIL_EMPTY` at `invitations[0].email` and `EMAIL_INVALID` at `invitations[1].email`. Neither message includes the submitted address.

Check directory availability after decoding. A well-formed email stays well formed, but the directory may go offline or an invitation may be accepted between the check and the write. Keep the write authoritative. Do not combine invalid addresses and directory outages into a single brand validator and expect the decoder to sort them out by tag. If separate checks return different error types, the decoder knows which check failed without inspecting a runtime union.

## Summarize survey responses without retaining every row

For a participation chart, count responses by department. For an average score, keep the count and total together so the dashboard can calculate both in one pass. These are alternative queries over the same response array.

```tangi
const participation = responses
    |> Stream.countBy(response => response.departmentId)

struct Stats {
    count: number = 0
    total: number = 0
}

const scores = responses
    |> Stream.reduceBy(
        key: response => response.departmentId,
        initial: lazy Stats {},
        reducer: (stats, response) => Stats {
            count: stats.count + 1,
            total: stats.total + response.score,
        },
    )
```

For rows `(Sales, 4)`, `(Support, 2)`, `(Sales, 5)`, the scores map holds Sales first with count 2 and total 9, then Support with count 1 and total 2. A department with no responses has no entry, which is different from a department whose average score is zero. Use `Array.groupBy` instead when a drill-down needs the individual responses.

## Limit one invitation campaign without monopolizing the mail service

Create `mail` once at application startup. Each campaign uses at most five slots; all campaigns together use at most twenty. Put the shared limit on the operation that sends mail, not on a parent job waiting for those same slots.

```tangi
const mail = Pool.create(20, maxPending: 100)

async fn sendCampaign(invitations: Array<Invitation>): Result<(), MailError> {
    invitations
        |> Stream.tryForEach(sendInvitation, concurrency: 5, pool: mail)
        |> await?
    Ok(())
}
```

The worker's first observed `Err` stops new sends for that campaign and signals outstanding workers. Already delivered mail stays delivered. If the pool refuses the campaign, consumption rejects instead. For a single interactive request that needs an immediate busy response, use `mail.tryRun(lazy sendInvitation(invitation))` and handle refusal before awaiting the accepted work.

## Configure the survey record before composing with JSON

The database stores timestamps as milliseconds and nullable columns. A legacy client expects ISO dates and calls the workspace an organization. Keep these decisions at their respective boundaries so neither leaks into survey logic.

```tangi
struct Survey {
    workspaceId: WorkspaceId
    createdAt: Date
    publishedAt: Option<Date>
}

const Database = Codec.policy({
    naming: Case.snake,
    option: Option.fromNull,
    codecs: [Date.epochMillis],
})
const Api = Codec.policy({ codecs: [Date.iso] })
const SurveyRow = Database.derive<Survey>()
const LegacySurvey = Api.derive<Survey>()
    .renameAll(Case.snake)
    .rename({ workspaceId: "organization_id" })

const LegacyJson = Json.text.to(LegacySurvey)
const LegacySchema = StandardSchema.derive(LegacySurvey)
```

`LegacyJson` consumes text. `LegacySchema` validates an already parsed object with the same record decoder. Renaming after composition would leave the target unclear: JSON text has no fields to rename. The database codec still uses `workspace_id`.

## Stop a survey preview before closing its connection

A preview subscribes to live updates over a disposable connection. Unsubscribing needs the connection, so register it after opening the connection. Clear the loading indicator even if opening fails.

```tangi
async fn preview(id: SurveyId): Result<(), PreviewError> {
    setLoading(true)
    defer setLoading(false)

    await using connection = openPreview(id).await?
    const subscription = connection.subscribe()
    defer subscription.unsubscribe().await

    renderPreview(connection).await?
    Ok(())
}
```

Here `unsubscribe` returns a promise of unit. If rendering returns `Err`, the block awaits unsubscribe, disposes the connection, then clears the indicator. If opening fails, only the indicator cleanup was registered. For a cleanup returning a typed result, use a deferred block and handle that result there; a second `?` cannot replace the original failure.

## Detect a changed survey secret without publishing it

```tangi
#[derive(Patch)]
struct Survey {
    id: SurveyId
    title: string
    tags: Array<string>
    #[sensitive]
    invitationSecret: string
}

struct PublicSurvey {
    id: SurveyId
    title: string
    tags: Array<string>
}

const changes = previous.diff(current)
const updated = previous.patch(changes)
const response = PublicSurvey { ...updated }
```

Suppose two reads produce separate arrays containing the same tags in the same order, but the invitation secret has rotated. The patch includes the new secret and omits the tags, even if a custom domain comparison treats surveys with the same ID as equal. `Debug.inspect` hides the secret in its output. The public projection actually leaves it out of the response. Sending the patch itself would disclose it.

## Choose whether survey processing can interleave

```tangi
const eager = rows
    |> Array.map(validateRow)
    |> Array.map(recordOutcome)

const incremental = rows
    |> Stream.map(validateRow)
    |> Stream.map(recordOutcome)
    |> Stream.collect
```

Suppose `validateRow` returns a typed result and `recordOutcome` writes an audit entry for either outcome. The array version validates every row before writing any entries. The sequential stream writes each entry before validating the next row. If a later validator throws, earlier stream entries have already been written. Pick the contract first; a skipped array fusion can be the correct compiler decision.

## Keep deployment mistakes visible

```tangi
#[validate((value) => value > 0)]
brand Positive = number

struct DatabaseConfig {
    #[sensitive]
    url: string
    maxConnections: Positive = Positive.literal(20)
}

struct AppConfig {
    database: DatabaseConfig
}

const env = Config.derive<AppConfig>(prefix: "APP_", separator: "__")
const config = env.decode({
    APP_DATABASE__URL: "postgresql://localhost/wavelength",
})?
```

Use a supplied record to test startup without mutating the process environment. Omitting `APP_DATABASE__MAX_CONNECTIONS` uses the checked default. Setting it to `"0"` fails the brand check; `"many"` fails number decoding. Neither silently selects the default. In production, `Config.load(env)?` reads the host environment.
