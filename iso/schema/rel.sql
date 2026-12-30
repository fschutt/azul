-- schema/rel.sql: the `rel` database (planning/architecture.md 4.1): the releases, their files and who approved them. Applied after common.sql.
--
-- AzCtl writes it, a server only reads it: an update needs this database and `ctl`, both read-only. So servers that flood their logs, which
-- lie in `bulk`, hold up no update. When it is lost, it is made again from the signed release.

create table if not exists releases (
  version text not null, target text not null, url text not null,
  sha256 text not null, sig text not null, created_at integer not null,
  primary key (version, target));
create table if not exists release_blobs (       -- the images' files in 1 MiB rows: target '<image_slug>/<artifact>' (kernel | iso | disk), version as in images; every chunk's SHA-256 is in the signed manifest
  version text not null, target text not null, seq integer not null, bytes blob not null,
  primary key (version, target, seq));
-- Release images (notes/plans/iso-images-in-turso.md section 3): hardware profiles, one image per arch, its chunks
-- in release_blobs, its signatures, the profiles it covers and the phone approvals that put it live. The states
-- and triggers are guard rails against operator mistakes, not a trust boundary: a node trusts only the
-- signature, the approval and its own checks (azlin_proto::image, azlin_proto::approval).
create table if not exists hw_profiles (        -- one server model as captured (iso/kernel/profiles/<slug>.toml at source_commit)
  slug text primary key check (length(slug) <= 40 and slug not glob '*[^a-z0-9-]*'),
  arch text not null check (arch in ('x86', 'arm64')),
  cpu_level text not null,              -- what the CPU supports: v1..v4, v80/v82/v90; an image may require at most this
  devices text not null,                -- canonical device lines "pci subsys class driver", sorted, newline-ended
  devices_sha256 text not null,         -- SHA-256 of `devices`; the signed manifest names it
  drivers text not null,                -- JSON array of the drivers that must be built in
  firmware text not null default '[]',  -- JSON array of firmware built in: the CPU's microcode, any driver firmware
  watchdog text,                        -- the watchdog identity init prefers
  boot_args text not null default '',   -- boot loader extras written to the server's ESP at provisioning
  file_sha256 text not null,            -- SHA-256 of the profile file at source_commit
  source_commit text not null,
  created_at integer not null,
  confirmed_at integer,                 -- a capture confirmed it; empty for a draft, which no uploaded image may cover
  retired_at integer);                  -- no server uses it; the slug stays taken
create table if not exists images (     -- one built image: one per arch for the generic line, one per profile for a per-class line
  id integer primary key,
  image_slug text not null,             -- 'generic-x86-v1' (generic line) or a profile slug (per-class line)
  version text not null,                -- an ordered release version (release::version_key), or a dev label
  arch text not null check (arch in ('x86', 'arm64')),
  cpu_baseline text not null,           -- the level the userspace was built for
  kernel_size integer not null,         -- copied from the manifest for queries and the GUI
  kernel_sha256 text not null,
  manifest text not null,               -- the canonical manifest, byte-exact as signed
  manifest_sha256 text not null,
  state text not null default 'uploaded' check (state in ('uploaded', 'verified', 'active', 'retired')),
  uploaded_at integer not null,
  uploaded_by text not null,            -- the signing key's id (no personal data)
  verified_at integer,                  -- set by `image verify` after reading every chunk back
  activated_at integer,
  retired_at integer,
  unique (image_slug, version),
  check (state <> 'active' or verified_at is not null),
  check (state <> 'retired' or retired_at is not null));
create table if not exists image_sigs (  -- one row per signing key; nodes need one valid one
  image_id integer not null references images(id),
  key_id text not null,                  -- release::key_id of the public key
  sig text not null,                     -- 'azlin-image-v1 <key id> <base64>' over the manifest
  signed_at integer not null,
  primary key (image_id, key_id));
create table if not exists image_profiles (   -- which profiles an image covers
  image_id integer not null references images(id),
  slug text not null references hw_profiles(slug),
  devices_sha256 text not null,          -- as the signed manifest names it
  primary key (image_id, slug));
create table if not exists image_approvals (  -- the phones' azlin-activate-v1 statements (KEYVAULT25 5.5), byte-exact as signed
  image_id integer not null references images(id),
  approval_text text not null,           -- the statement and its sig= line
  primary key (image_id, approval_text));
create table if not exists approver_sets (    -- the azlin-approvers-v1 lists (KEYVAULT25 5.5); a node walks them from the one it holds
  seq integer primary key,               -- 1 is the genesis list
  doc text not null,                     -- the list document (seq, prev_sha256, the approvers)
  sigs text not null);                   -- signatures of two different groups: release current, release next, an approver of list seq-1
create index if not exists images_by_state on images(state, arch);
create index if not exists image_profiles_by_slug on image_profiles(slug);
create trigger if not exists hw_profiles_never_deleted before delete on hw_profiles begin select raise(abort, 'profiles are retired, never deleted: a slug is never reused'); end;
create trigger if not exists hw_profiles_frozen before update of arch, cpu_level, devices, devices_sha256, drivers, firmware on hw_profiles when (new.arch is not old.arch or new.cpu_level is not old.cpu_level or new.devices is not old.devices or new.devices_sha256 is not old.devices_sha256 or new.drivers is not old.drivers or new.firmware is not old.firmware) and exists (select 1 from image_profiles where slug = old.slug) begin select raise(abort, 'an image covers this profile: changed hardware needs a new slug'); end;
create trigger if not exists images_forward_only before update of state on images when not ((old.state = 'uploaded' and new.state in ('verified', 'retired')) or (old.state = 'verified' and new.state in ('active', 'retired')) or (old.state = 'active' and new.state = 'retired') or old.state = new.state) begin select raise(abort, 'image states move forward only: uploaded, verified, active, retired'); end;
create trigger if not exists images_signed_before_verified before update of state on images when new.state = 'verified' and old.state <> 'verified' and not exists (select 1 from image_sigs where image_id = new.id) begin select raise(abort, 'an image is verified only with a signature'); end;
create trigger if not exists images_approved_before_active before update of state on images when new.state = 'active' and old.state <> 'active' and json_extract(new.manifest, '$.channel') = 'release' and not exists (select 1 from image_approvals where image_id = new.id) begin select raise(abort, 'a release image becomes active only with a phone approval'); end;
create trigger if not exists images_no_draft_active before update of state on images when new.state = 'active' and old.state <> 'active' and exists (select 1 from image_profiles p join hw_profiles h on h.slug = p.slug where p.image_id = new.id and h.confirmed_at is null) begin select raise(abort, 'the image covers a draft profile: capture and confirm it first'); end;
create trigger if not exists images_bytes_frozen before update of image_slug, version, arch, cpu_baseline, kernel_sha256, manifest, manifest_sha256 on images begin select raise(abort, 'an image never changes its bytes: upload a new version'); end;
create trigger if not exists images_never_deleted before delete on images begin select raise(abort, 'images are retired, never deleted'); end;
create trigger if not exists image_profiles_match before insert on image_profiles when new.devices_sha256 is not (select devices_sha256 from hw_profiles where slug = new.slug) begin select raise(abort, 'the manifest names another device set than the profile'); end;
create trigger if not exists image_profiles_confirmed before insert on image_profiles when (select confirmed_at from hw_profiles where slug = new.slug) is null begin select raise(abort, 'a draft profile: capture and confirm it before an image covering it is uploaded'); end;
create trigger if not exists release_blobs_pinned before delete on release_blobs when exists (select 1 from images i where i.version = old.version and old.target like i.image_slug || '/%' and i.state in ('verified', 'active')) begin select raise(abort, 'the chunks of a verified or active image are not deleted; retire it first'); end;
create trigger if not exists approver_sets_append_only before update on approver_sets begin select raise(abort, 'an approver list never changes: append the next one'); end;
create trigger if not exists approver_sets_never_deleted before delete on approver_sets begin select raise(abort, 'approver lists are never deleted'); end;
create trigger if not exists image_approvals_never_deleted before delete on image_approvals begin select raise(abort, 'approvals are never deleted'); end;
