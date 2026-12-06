-- Avatars are now drawn from the username, as `style:color`. The bundled pictures
-- (`person1`..`person4`) are gone, and plain `initials` predates colors: both become
-- initials in the automatic color.

UPDATE member SET avatar = 'initials:auto' WHERE avatar NOT LIKE '%:%';
