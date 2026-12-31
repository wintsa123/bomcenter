ALTER TABLE parts ADD COLUMN resource_match text, ADD COLUMN step_model bytea;
CREATE FUNCTION reset_part_match() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.mpn,NEW.value,NEW.manufacturer,NEW.package,NEW.supplier_part,NEW.dedupe_key)
       IS DISTINCT FROM (OLD.mpn,OLD.value,OLD.manufacturer,OLD.package,OLD.supplier_part,OLD.dedupe_key) THEN
        NEW.resource_match := NULL;
        DELETE FROM part_images WHERE part_id=OLD.id AND source='jlc';
    END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER reset_part_match BEFORE UPDATE OF mpn,value,manufacturer,package,supplier_part,dedupe_key
    ON parts FOR EACH ROW EXECUTE FUNCTION reset_part_match();
