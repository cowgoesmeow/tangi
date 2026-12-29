import { useState } from 'react'
import { approveAction, resetAction, submitAction, canApprove, canSubmit, initialReview, pendingTitles, statusLabel, transition } from './review.tg'

export function TangiReview({ title }: { title: string }) {
  const [state, setState] = useState(initialReview)
  const [checked, setChecked] = useState(false)
  const pending = pendingTitles([
    { title: 'Review the content', complete: checked },
    { title: 'Check the preview', complete: true },
  ])

  return (
    <section aria-label="Tangi publishing workflow">
      <h2>{title}</h2>
      <p role="status">{statusLabel(state)}</p>
      <label>
        <input type="checkbox" checked={checked} disabled={!canSubmit(state)} onChange={event => setChecked(event.target.checked)} />
        Content reviewed
      </label>
      <p>{pending.length ? `Remaining: ${pending.join(', ')}` : 'Ready to submit'}</p>
      <button type="button" disabled={!canSubmit(state) || pending.length > 0} onClick={() => setState(current => transition(current, submitAction()))}>Submit for review</button>
      <button type="button" disabled={!canApprove(state)} onClick={() => setState(current => transition(current, approveAction()))}>Publish</button>
      <button type="button" onClick={() => { setState(current => transition(current, resetAction())); setChecked(false) }}>Reset draft</button>
    </section>
  )
}
