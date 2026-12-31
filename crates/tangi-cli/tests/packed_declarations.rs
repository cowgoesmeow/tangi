#[path = "fixtures/packed_monorepo/harness.rs"]
pub mod harness;

#[test]
fn packed_declarations_have_named_public_contracts_without_implementation_exports() {
    harness::verify_packed_domain_files(
        "export {};",
        &[
            (
                "index.tg",
                r#"export { User, identity, PublicUser } from "./domain""#,
            ),
            (
                "domain.tg",
                r#"
internal struct InternalLabel { value: string }
internal fn internalLabel(value: string): InternalLabel { InternalLabel { value } }
export struct User { name: string }
impl User {
    export fn new(name: string): User { User { name: internalLabel(name).value } }
    export fn greeting(self): string { self.name }
    internal fn secret(self): string { self.name }
    fn privateName(self): string { self.name }
}
export type PublicUser = User
export fn identity(value: PublicUser): PublicUser { value }
"#,
            ),
        ],
        r#"
import * as domain from '@app/domain';
import { User, identity, type PublicUser } from '@app/domain';
type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends
  (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
type PublicValues = Assert<Equal<keyof typeof domain, 'User' | 'PublicUser' | 'identity'>>;
type ConstructorInput = Assert<Equal<Parameters<typeof User.new>, [name: string]>>;
type MethodOutput = Assert<Equal<ReturnType<typeof User.greeting>, string>>;
type IdentityOutput = Assert<Equal<ReturnType<typeof identity>, PublicUser>>;
const value: PublicUser = identity(User.new('Ada'));
if (User.greeting(value) !== 'Ada') throw Error('named public declarations');
if (Object.keys(domain).sort().join(',') !== 'PublicUser,User,identity') throw Error('implementation exports leaked');
if (Object.keys(User).sort().join(',') !== 'greeting,new') throw Error('hidden companion method leaked');
if (false) {
  // @ts-expect-error a private method must not appear on the public companion
  User.secret(value);
  // @ts-expect-error a file-local method must also stay off the public companion
  User.privateName(value);
}
// @ts-expect-error an internal dependency is not a public type export
import type { InternalLabel } from '@app/domain';
// @ts-expect-error a private module helper is not a public export
import type { internalLabel } from '@app/domain';
// @ts-expect-error mangled method implementations are not part of the public API
import type { User__greeting } from '@app/domain';
"#,
    );
}
