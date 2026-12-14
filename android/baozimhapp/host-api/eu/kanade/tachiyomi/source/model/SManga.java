package eu.kanade.tachiyomi.source.model;

public interface SManga {
    Companion Companion = new Companion();

    String getUrl();
    String getTitle();
    String getAuthor();
    String getGenre();
    String getThumbnail_url();
    int getStatus();
    boolean getInitialized();
    void setUrl(String url);
    void setTitle(String title);
    void setAuthor(String author);
    void setArtist(String artist);
    void setGenre(String genre);
    void setThumbnail_url(String url);
    void setDescription(String description);
    void setStatus(int status);
    void setInitialized(boolean initialized);

    final class Companion {
        public SManga create() {
            return new SManga() {
                private String url;
                private String title;
                private String author;
                private String genre;
                private String thumbnail;
                private int status;
                private boolean initialized;

                public String getUrl() { return url; }
                public String getTitle() { return title; }
                public String getAuthor() { return author; }
                public String getGenre() { return genre; }
                public String getThumbnail_url() { return thumbnail; }
                public int getStatus() { return status; }
                public boolean getInitialized() { return initialized; }
                public void setUrl(String value) { url = value; }
                public void setTitle(String value) { title = value; }
                public void setAuthor(String value) { author = value; }
                public void setArtist(String value) {}
                public void setGenre(String value) { genre = value; }
                public void setThumbnail_url(String value) { thumbnail = value; }
                public void setDescription(String value) {}
                public void setStatus(int value) { status = value; }
                public void setInitialized(boolean value) { initialized = value; }
            };
        }
    }
}
