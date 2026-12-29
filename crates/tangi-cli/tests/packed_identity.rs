#[path = "fixtures/packed_monorepo/harness.rs"]
mod harness;

#[test]
fn packed_declarations_preserve_external_nominal_identity() {
    harness::verify_packed_domain(
        r#"
export class Ticket {
  private readonly identity = 'ticket';
  constructor(public readonly label: string) {}
  describe(): string { return `${this.identity}:${this.label}`; }
}
export function ticket(label: string): Ticket { return new Ticket(label); }
export function describe(ticket: Ticket): string { return ticket.describe(); }
"#,
        r#"
import trusted { Ticket, ticket, describe } from "@qualification/sdk"
export type PublicTicket = Ticket
export fn open(label: string) { ticket(label) }
export fn label(value: PublicTicket) { describe(value) }
"#,
        r#"
import { open, label, type PublicTicket } from '@app/domain';
import { Ticket } from '@qualification/sdk';
const publicTicket: PublicTicket = open('Ada');
const original: Ticket = publicTicket;
const roundtrip: PublicTicket = new Ticket('Lin');
if (!(original instanceof Ticket) || label(publicTicket) !== 'ticket:Ada'
    || label(roundtrip) !== 'ticket:Lin') throw Error('external package identity');
if (false) {
  // @ts-expect-error a structural lookalike is not the original private-field class
  const forged: PublicTicket = { label: 'fake', describe: () => 'fake' };
  // @ts-expect-error an input cannot silently lose its external nominal identity
  label({ label: 'fake', describe: () => 'fake' });
  // @ts-expect-error inferred foreign output retains its class identity
  const wrong: number = open('Ada');
}
"#,
    );
}
